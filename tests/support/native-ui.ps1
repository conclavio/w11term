Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class FixtureMessages {
    [StructLayout(LayoutKind.Sequential)]
    struct GuiThreadInfo {
        public int Size, Flags;
        public IntPtr Active, Focus, Capture, MenuOwner, MoveSize, Caret;
        public int Left, Top, Right, Bottom;
    }
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hwnd, out uint pid);
    [DllImport("user32.dll")] static extern bool GetGUIThreadInfo(uint thread, ref GuiThreadInfo info);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr hwnd, uint flags);
    static IntPtr ThreadFocus(uint thread) {
        var info = new GuiThreadInfo { Size = Marshal.SizeOf(typeof(GuiThreadInfo)) };
        return GetGUIThreadInfo(thread, ref info) ? info.Focus : IntPtr.Zero;
    }
    public static IntPtr ForegroundFocus() { return ThreadFocus(0); }
    public static IntPtr WindowRoot(IntPtr hwnd) {
        return hwnd == IntPtr.Zero ? hwnd : GetAncestor(hwnd, 2); // GA_ROOT
    }
    public static bool HasForegroundInput(IntPtr window) {
        var foreground = GetForegroundWindow();
        return InputMatches(window, foreground, ForegroundFocus()) &&
            GetForegroundWindow() == foreground;
    }
    static bool InputMatches(IntPtr window, IntPtr foreground, IntPtr focus) {
        if (foreground == IntPtr.Zero || window == IntPtr.Zero) return false;
        if (foreground == window || WindowRoot(foreground) == window) return true;
        uint expectedPid, foregroundPid;
        if (GetWindowThreadProcessId(window, out expectedPid) == 0 ||
            GetWindowThreadProcessId(foreground, out foregroundPid) == 0 ||
            foregroundPid != expectedPid) return false;
        // Same-process helper HWNDs can be foreground while input remains in
        // the terminal. Require the foreground input queue's real focus root.
        return focus == window || WindowRoot(focus) == window;
    }
    public static IntPtr FocusedWindow(IntPtr root, uint expectedPid) {
        uint pid;
        uint thread = GetWindowThreadProcessId(root, out pid);
        if (thread == 0 || pid != expectedPid) return IntPtr.Zero;
        var focus = ThreadFocus(thread);
        if (focus == IntPtr.Zero) return IntPtr.Zero;
        GetWindowThreadProcessId(focus, out pid);
        return pid == expectedPid ? focus : IntPtr.Zero;
    }
    [DllImport("user32.dll", SetLastError=true)] public static extern bool PostMessage(
        IntPtr hwnd, uint msg, UIntPtr key, IntPtr detail);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr window);
    [DllImport("user32.dll")] public static extern bool ShowWindowAsync(IntPtr window, int command);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr window);
    [DllImport("user32.dll")] public static extern uint GetDpiForWindow(IntPtr window);
    [DllImport("user32.dll")] private static extern uint MapVirtualKeyW(uint key, uint mapping);
    public static bool PostKey(IntPtr hwnd, uint msg, uint key) {
        uint detail = 0;
        if (msg == 0x100 || msg == 0x101) { // WM_KEYDOWN / WM_KEYUP
            uint scan = MapVirtualKeyW(key, 4); // MAPVK_VK_TO_VSC_EX, including the E0 prefix
            detail = 1 | ((scan & 0xff) << 16);
            // Windows can report the shared keypad scan for arrows/navigation. The
            // generic fixtures press the dedicated cluster; keypad fixtures encode their own.
            if ((scan >> 8) == 0xe0 || (key >= 0x21 && key <= 0x28) || key == 0x2d || key == 0x2e)
                detail |= 1u << 24;
            // TranslateMessage treats a release with the transition bit clear as another press.
            if (msg == 0x101) detail |= 0xc0000000u;
        }
        return PostMessage(hwnd, msg, new UIntPtr(key), new IntPtr(unchecked((int)detail)));
    }
}
'@

# The SSH fixture opens this file for append on each DATA packet. Keep the
# reader open across delivery so every packet can be traced even during a poll.
function Open-PeerTraceReader([string]$Path) {
    $stream = [IO.File]::Open($Path, [IO.FileMode]::Open, [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
    return [IO.BinaryReader]::new($stream)
}
function Read-PeerTrace([IO.BinaryReader]$Reader) {
    $Reader.BaseStream.Position = 0
    return ,$Reader.ReadBytes([int]$Reader.BaseStream.Length)
}

function Close-FixtureApp([Diagnostics.Process]$Process) {
    try {
        if ($Process.HasExited) { return }
        $null = $Process.CloseMainWindow()
        if ($Process.WaitForExit(5000)) { return }
        try {
            $Process.Kill()
        } catch {
            # Windows can reject termination while the child is already
            # exiting. Give its handle the same deadline as a successful Kill.
            if ($Process.WaitForExit(5000)) { return }
            throw
        }
        if (!$Process.WaitForExit(5000)) {
            throw "Fixture process $($Process.Id) did not exit after termination"
        }
    } finally { $Process.Dispose() }
}

# Give the app permission to finish its write while the fixture polls.
function Read-ClipboardFixture {
    try {
        $stream = [IO.File]::Open($env:W11TERM_TEST_COPY_FILE, [IO.FileMode]::Open,
            [IO.FileAccess]::Read, [IO.FileShare]::ReadWrite)
    } catch [IO.FileNotFoundException] {
        return $null
    } catch [IO.IOException] {
        if (($_.Exception.HResult -band 0xffff) -in 32,33) { return $null }
        throw
    }
    $reader = [IO.StreamReader]::new($stream)
    try { $reader.ReadToEnd() } finally { $reader.Dispose() }
}

function Assert-SftpPickerCopy($Editor, [string]$Expected) {
    if (!$env:W11TERM_TEST_COPY_FILE) { throw 'Missing clipboard fixture' }
    $button = [System.Windows.Automation.ControlType]::Button
    $query = $Editor.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    $before = $query.Current.Value
    [IO.File]::WriteAllText($env:W11TERM_TEST_COPY_FILE, 'before-copy')
    Invoke-Button (Wait-Until 'enabled remote path copy' {
        $item = Find-Element 'Copy selected remote path' $button -Visible
        if ($item -and $item.Current.IsEnabled) { $item }
    })
    $null = Wait-Until "copy literal path $Expected and return to the filter" {
        (Read-ClipboardFixture) -ceq $Expected -and $Editor.Current.HasKeyboardFocus -and
            $query.Current.Value -ceq $before
    }
}

function Read-ExplorerTrace {
    Read-AtomicFixtureJson $env:W11TERM_TEST_EXPLORER_TRACE
}

function Read-AtomicFixtureText([string]$Path) {
    try {
        # The app publishes this JSON with an atomic rename on NTFS.
        $sharing = [IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete
        $trace = [IO.File]::Open($Path, [IO.FileMode]::Open,
            [IO.FileAccess]::Read, $sharing)
    } catch [IO.FileNotFoundException] {
        return
    } catch [IO.IOException] {
        if (($_.Exception.HResult -band 0xffff) -in 32,33) { return }
        throw
    }
    $reader = [IO.StreamReader]::new($trace)
    try { $reader.ReadToEnd() } finally { $reader.Dispose() }
}

function Read-AtomicFixtureJson([string]$Path) {
    $raw = Read-AtomicFixtureText $Path
    if ($null -ne $raw) { $raw | ConvertFrom-Json }
}

function Read-NativeDocumentText([System.Windows.Automation.AutomationElement]$Element) {
    try {
        $pattern = $null
        $textPattern = [System.Windows.Automation.TextPattern]::Pattern
        if ($Element -and $Element.TryGetCurrentPattern($textPattern, [ref]$pattern) -and $pattern) {
            $document = $pattern.DocumentRange
            if ($document) { $document.GetText(-1) }
        }
    } catch {
        # A viewer can replace the text element while automation is reading it.
        if (!(Test-RetiredNativeProvider $_)) { throw }
    }
}

function Wait-Until([string]$Description, [scriptblock]$Probe, [int]$TimeoutSeconds = 15) {
    $until = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds)
    do {
        if ($app.HasExited) { throw "w11term exited with code $($app.ExitCode) while waiting for $Description" }
        $answer = & $Probe
        if ($answer) { return $answer }
        Start-Sleep -Milliseconds 80
    } while ([DateTime]::UtcNow -lt $until)
    throw "Timed out waiting for $Description"
}
function Find-OwnedDialog([string]$Title) {
    $hwnd = [FixtureDialog]::FindOwnedDialog($app.Id, $window, $Title)
    if ($hwnd -ne [IntPtr]::Zero) { return $hwnd }
}
function Get-ExportSuggestion([IntPtr]$Dialog, [string]$Original) {
    Wait-Until "timestamped suggestion for '$Original'" {
        [FixtureDialog]::TimestampedFilename($Dialog, $Original)
    }
}
function Set-ExportFixtureName([IntPtr]$Dialog, [string]$Original) {
    # Keep deterministic fixture paths after checking the timestamped suggestion.
    $null = Wait-Until "timestamped suggestion for '$Original'" {
        [FixtureDialog]::SetTimestampedFilename($Dialog, $Original, $Original)
    }
}
function Open-SharedFolderPicker([string]$IdentityLabel) {
    Open-VerifiedPicker ('Add folder' + [char]0x2026) 'Choose a folder to share' {
        Find-Element $IdentityLabel
    }
}
function Open-VerifiedPicker([string]$TriggerName, [string]$PickerTitle, [scriptblock]$Ready, [switch]$Visible) {
    $button = [System.Windows.Automation.ControlType]::Button
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $state = @{ nextProbe = 0; attempts = 0; last = 'waiting for trigger' }
    try {
        Wait-Until "owned picker '$PickerTitle' from '$TriggerName'" {
            $dialog = Find-OwnedDialog $PickerTitle
            if ($dialog) { return $dialog }
            # During shell startup, poll Win32 for the owned dialog before
            # querying the modal owner via UI Automation again.
            if ($timer.ElapsedMilliseconds -lt $state.nextProbe -or $state.attempts -ge 3) { return }
            try {
                $item = Find-Element $TriggerName $button -Visible:$Visible
                if (!$item) { $state.last = 'trigger unavailable'; return }
                # A disabled control is a snapshot. Recheck it after a pause,
                # never invoke while busy and require fresh target readiness.
                if (!$item.Current.IsEnabled) {
                    $state.last = 'trigger disabled'
                    $state.nextProbe = $timer.ElapsedMilliseconds + 500
                    return
                }
                if (!(& $Ready)) { $state.last = 'target not ready'; return }
                $dialog = Find-OwnedDialog $PickerTitle
                if ($dialog) { return $dialog }
                if (!$item.Current.IsEnabled) { return }
                $state.nextProbe = $timer.ElapsedMilliseconds + 1500
                $state.attempts++
                $state.last = 'invoked'
                Invoke-Button $item
            } catch {
                if (!(Test-RetiredNativeProvider $_)) { throw }
                $state.last = 'trigger retired'
            }
        } -TimeoutSeconds 30
    } catch {
        $windows = [FixtureDialog]::DescribeWindows($app.Id)
        throw "$_ Owner $window. Attempts $($state.attempts). Last probe $($state.last). Windows $windows"
    }
}
function Wait-OwnedDialog([string]$Title) {
    try {
        Wait-Until "owned dialog '$Title'" { Find-OwnedDialog $Title }
    } catch {
        $visible = [FixtureDialog]::DescribeWindows($app.Id)
        throw "$_ Expected owner $window. Visible windows: $visible"
    }
}
function Save-ComparisonDialog([string]$Title, [string]$Destination, [string]$Format) {
    $dialog = Wait-OwnedDialog $Title
    $name = [IO.Path]::GetFileName($Destination)
    # Complete filename editing before choosing the format. Leaving the editor
    # can apply a filename suggestion and change the Shell's current filter.
    $ready = @{ previous = $false }
    $null = Wait-Until "confirm '$Format' and save '$name' in '$Title'" {
        if ((Find-OwnedDialog $Title) -ne $dialog) { return $false }
        $current = [FixtureDialog]::ConfirmDialogFilename($dialog, $Destination) -and
            (!$Format -or [FixtureDialog]::SelectFileType($dialog, $Format))
        $confirmed = $current -and $ready.previous
        $ready.previous = $current
        # Recheck the type and name if the Save button is not ready yet.
        # Once the click is posted, do not send it again or accept an overwrite.
        $confirmed -and [FixtureDialog]::ClickButton($dialog, 1)
    }
    try {
        $null = Wait-Until "'$Title' closes after saving '$name'" { !(Find-OwnedDialog $Title) }
    } catch {
        $visible = [FixtureDialog]::DescribeWindows($app.Id)
        throw "$_ Format '$Format'. Visible fixture windows: $visible"
    }
}
function Enter-OpenDialogPath([IntPtr]$Dialog, [ValidateNotNullOrEmpty()][string]$Path) {
    $null = Wait-Until "enter '$([IO.Path]::GetFileName($Path))' in the open dialog" {
        [FixtureDialog]::SetCommonDialogFilename($Dialog, $Path) -or
            [FixtureDialog]::SetFilename($Dialog, $Path, '')
    }
}
function Select-DialogItem([IntPtr]$Dialog, [string]$Name, [switch]$Add, [switch]$IncludeOffscreen) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($Dialog)
    $byName = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, $Name)
    $selectable = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::IsSelectionItemPatternAvailableProperty, $true)
    $match = [System.Windows.Automation.AndCondition]::new($byName, $selectable)
    $itemsViewName = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, 'Items View')
    $browse = @{ Next = 0.0; Clock = [Diagnostics.Stopwatch]::new() }
    $descendants = [System.Windows.Automation.TreeScope]::Descendants
    $null = Wait-Until "native picker selection '$Name'" {
        $item = $root.FindFirst($descendants, $match)
        if (!$item -and $IncludeOffscreen) {
            $itemsView = $root.FindFirst($descendants, $itemsViewName)
            if (!$itemsView) { return }
            $container = $null
            if ($itemsView.TryGetCurrentPattern([System.Windows.Automation.ItemContainerPattern]::Pattern, [ref]$container)) {
                try {
                    $item = $container.FindItemByProperty($null, [System.Windows.Automation.AutomationElement]::NameProperty, $Name)
                    $virtual = $null
                    if ($item -and $item.TryGetCurrentPattern([System.Windows.Automation.VirtualizedItemPattern]::Pattern, [ref]$virtual)) {
                        $virtual.Realize()
                    }
                } catch [System.ArgumentException], [System.Windows.Automation.ElementNotAvailableException] {
                    $item = $null
                }
            }
            if (!$item -and $browse.Next -le 100 -and
                (!$browse.Clock.IsRunning -or $browse.Clock.ElapsedMilliseconds -gt 300)) {
                $scroll = $null
                if ($itemsView.TryGetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern, [ref]$scroll) -and
                    $scroll.Current.VerticallyScrollable) {
                    $scroll.SetScrollPercent([System.Windows.Automation.ScrollPattern]::NoScroll, $browse.Next)
                    $step = [Math]::Max(1.0, $scroll.Current.VerticalViewSize / 2.0)
                    $browse.Next = if ($browse.Next -eq 100) { 101 } else { [Math]::Min(100.0, $browse.Next + $step) }
                    $browse.Clock.Restart()
                }
            }
        }
        if ($item) {
            $selection = $null
            if (!$item.TryGetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern, [ref]$selection)) { return }
            if (!$selection.Current.IsSelected) {
                if ($Add) { $selection.AddToSelection() } else { $selection.Select() }
            }
            return $selection.Current.IsSelected
        }
    }
}
function Wait-InputWindow {
    # The GUI replaces its bootstrap title only after installing the HWND's input route.
    $prefix = 'w11term ' + [char]0xb7 + ' '
    return Wait-Until 'the fixture window to bind its keyboard' {
        $app.Refresh()
        if ($app.MainWindowHandle -ne [IntPtr]::Zero -and ([string]$app.MainWindowTitle).StartsWith($prefix)) {
            $app.MainWindowHandle
        }
    }
}
function Wait-InteractiveFixtureWindow {
    $window = Wait-InputWindow
    # The HWND title can be set before WinUI finishes its first layout. Wait
    # for the live toolbar instead of forcing a minimize during activation.
    if ([FixtureMessages]::IsIconic($window)) {
        $null = [FixtureMessages]::ShowWindowAsync($window, 9)
    }
    $null = Wait-Until 'fixture toolbar to finish loading' {
        Find-Element 'New tab' ([System.Windows.Automation.ControlType]::Button) -Visible
    }
    if (![FixtureMessages]::HasForegroundInput($window)) {
        $null = [FixtureMessages]::SetForegroundWindow($window)
    }
    $null = Wait-Until 'fixture window to receive keyboard input' {
        if ([FixtureMessages]::IsIconic($window)) { return $false }
        if ([FixtureMessages]::HasForegroundInput($window)) { return $true }
        # Windows can decline background activation. Focus a real UIA child
        # in this fixture, re-resolving it if startup remounts the toolbar.
        try {
            $control = Find-Element 'New tab' ([System.Windows.Automation.ControlType]::Button) -Visible
            if ($control -and $control.Current.IsEnabled) { $control.SetFocus() }
        } catch [System.Windows.Automation.ElementNotAvailableException] {
            return $false
        }
        if ([FixtureMessages]::HasForegroundInput($window)) { return $true }
        # A private test desktop can have no system foreground window. The
        # fixture posts to its own HWND, so verify this input queue directly.
        if ([FixtureMessages]::GetForegroundWindow() -eq [IntPtr]::Zero) {
            $focused = [FixtureMessages]::FocusedWindow($window, $app.Id)
            return $focused -ne [IntPtr]::Zero -and [FixtureMessages]::WindowRoot($focused) -eq $window
        }
        $false
    }
    return $window
}

function Get-VisibleCaption([string]$Title, $item = $null) {
    if (!$item) { $item = Find-Element $Title ([System.Windows.Automation.ControlType]::TabItem) -Visible }
    if (!$item) { return }
    $text = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Text)
    $child = $item.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $text)
    if ($child -and !$child.Current.IsOffscreen) { $child.Current.Name }
}
function Get-ControlManifestPath([int]$ProcessId) {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = [Security.Principal.WindowsPrincipal]::new($identity)
    if ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)) {
        return Join-Path $env:ProgramData "w11term\elevated\$($identity.User.Value)\instances\$ProcessId.json"
    }
    return Join-Path $env:LOCALAPPDATA "w11term\instances\$ProcessId.json"
}
function Control([string[]]$Command) {
    $reply = & $Cli --pid $app.Id @Command | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0 -or -not $reply.ok) { throw "Control request failed: $Command $($reply.error)" }
    return $reply.result
}
function Open-ComparisonAfterDialog([int]$WindowId, [string]$Path) {
    # WinUI can remove the dialog buttons before delivering its Closed callback.
    Wait-Until 'the previous comparison to finish closing' {
        $reply = & $Cli --pid $app.Id open-diagnostic --window $WindowId --kind file-comparison --file $Path | ConvertFrom-Json
        if ($LASTEXITCODE -eq 1 -and $reply.error -like 'The window is busy*') { return }
        [pscustomobject]@{ ExitCode = $LASTEXITCODE; Reply = $reply }
    }
}
function Get-PaneSplitCost([long]$Pane) {
    $g = Control @('inspect','--pane',"$Pane")
    if ($g.pixel_width -gt 0 -and $g.pixel_height -gt 0 -and $g.dpi -gt 0) {
        # Every extra pane needs two 12 DIP margins, two 1 DIP borders and a
        # 6 DIP divider. Each extra row also has its own 26 DIP status line.
        $scale = $g.dpi / 96.0
        return [pscustomobject]@{
            Columns = 32 * $scale * $g.cols / $g.pixel_width
            Rows = 58 * $scale * $g.rows / $g.pixel_height
        }
    }
}
function Get-PaneCellHeight([int]$Pane) {
    $geometry = Control @('inspect','--pane',"$Pane")
    if ($geometry.dpi -gt 0 -and $geometry.rows -gt 0 -and $geometry.pixel_height -gt 0) {
        $geometry.pixel_height / $geometry.rows
    }
}
function Copy-ModeOpen {
    $dot = ' ' + [char]0xb7 + ' '
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $text = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Text)
    foreach ($label in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $text)) {
        if ($label.Current.Name.StartsWith("Copy mode$dot")) { return $true }
    }
    return $false
}
function Find-CaptureClock([int]$Limit) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $id = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, 'w11term-capture-elapsed')
    $item = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $id)
    if ($item -and !$item.Current.IsOffscreen -and $item.Current.Name -match "^Elapsed \d+:\d\d . Capture limit $Limit s$") {
        return $item.Current.Name
    }
}

function Find-VisibleProgressBar([string]$Name) {
    # WinUI's ProgressBarAutomationPeer prefixes the name with localized
    # status text while the bar is indeterminate.
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $bars = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::ProgressBar)
    foreach ($bar in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $bars)) {
        $info = $bar.Current
        if (!$info.IsOffscreen -and $info.BoundingRectangle.Width -gt 0 -and $info.BoundingRectangle.Height -gt 0 -and
            $info.Name.EndsWith($Name, [StringComparison]::Ordinal)) { return $bar }
    }
}

function Find-Element([string]$Name, [System.Windows.Automation.ControlType]$Type, [switch]$Visible) {
    $condition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, $Name)
    if ($Type) {
        $byType = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $Type)
        $condition = [System.Windows.Automation.AndCondition]::new($condition, $byType)
    }
    if ($Visible) {
        $onScreen = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::IsOffscreenProperty, $false)
        $condition = [System.Windows.Automation.AndCondition]::new($condition, $onScreen)
    }
    Find-NativeFixtureElement $condition
}
function Find-NativeFixtureElement([System.Windows.Automation.Condition]$Condition) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $found = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
    if ($found) { return $found }
    # WinUI may expose a flyout as a sibling of the main HWND.
    $processCondition = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ProcessIdProperty, $app.Id)
    $popups = [System.Windows.Automation.AutomationElement]::RootElement.FindAll(
        [System.Windows.Automation.TreeScope]::Children, $processCondition)
    foreach ($popup in $popups) {
        $found = $popup.FindFirst([System.Windows.Automation.TreeScope]::Subtree, $condition)
        if ($found) { return $found }
    }
}
function Invoke-Button($Element) {
    $Element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern).Invoke()
}
function Expand-TabCategory([string]$Name) {
    $category = Wait-Until "'$Name' tab menu category" { Find-Element $Name ([System.Windows.Automation.ControlType]::MenuItem) }
    $category.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
}
function Invoke-TabMenuAction([string]$Name, [string[]]$Submenu = @()) {
    Invoke-NativeFlyoutAction 'Tab menu' $Name 'Settings' -Submenu $Submenu -VisibleItem:([bool]$Submenu)
}
function Invoke-NativeFlyoutAction([string]$TriggerName, [string]$Name, [string]$Anchor, [string[]]$Submenu = @(), [switch]$VisibleItem) {
    $button = [System.Windows.Automation.ControlType]::Button
    $menu = [System.Windows.Automation.ControlType]::MenuItem
    $lastInvoke = [Diagnostics.Stopwatch]::new()
    $path = (@($TriggerName) + $Submenu) -join ' > '
    $probe = {
        try {
            # WinUI may scroll the root menu at high DPI. A direct item can
            # still be invoked through UIA outside the visible scroll area.
            $item = Find-Element $Name $menu -Visible:$VisibleItem
            if ($item) {
                if ($item.Current.IsEnabled) { return $item }
                return
            }
            # A submenu can outlive its parent during the close animation.
            # Reacquire the deepest visible ancestor on every poll.
            for ($level = $Submenu.Count - 1; $level -ge 0; $level--) {
                $category = Find-Element $Submenu[$level] $menu -Visible
                if (!$category) { continue }
                $expand = $category.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern)
                if ($expand.Current.ExpandCollapseState -eq 'Collapsed') { $expand.Expand() }
                return
            }
            if (!(Find-Element $Anchor $menu -Visible) -and
                (!$lastInvoke.IsRunning -or $lastInvoke.ElapsedMilliseconds -ge 500)) {
                # WinUI can report the old menu hidden before its close animation releases the trigger.
                $trigger = Find-Element $TriggerName $button -Visible
                if ($trigger -and $trigger.Current.IsEnabled) {
                    $lastInvoke.Restart()
                    Invoke-Button $trigger
                }
            }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    try {
        $action = Wait-Until "'$Name' in $path" $probe
    } catch {
        $trigger = Find-Element $TriggerName $button
        $item = Find-Element $Name $menu
        throw "$_ Trigger enabled=$($trigger.Current.IsEnabled) Offscreen=$($trigger.Current.IsOffscreen) Item=$($item.Current.Name) Enabled=$($item.Current.IsEnabled) Offscreen=$($item.Current.IsOffscreen)"
    }
    # Once invoked, retry only the visibility check. A closing menu may
    # disappear from UI Automation between obtaining its HWND and reading it.
    Invoke-Button $action
    $null = Wait-Until "the $path flyout closes after '$Name'" {
        try {
            foreach ($entry in @($Name, $Anchor) + $Submenu) {
                if (Find-Element $entry $menu -Visible) { return $false }
            }
            return $true
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
            return $false
        }
    }
}
function Get-NativeMenuAction([string]$TriggerName, [string]$Name, [string]$Submenu, [switch]$AllowDisabled, [scriptblock]$Reveal, [switch]$VisibleItem) {
    $button = [System.Windows.Automation.ControlType]::Button
    $menu = [System.Windows.Automation.ControlType]::MenuItem
    try {
        Invoke-Button (Wait-Until "'$TriggerName' button" {
            $visibleTrigger = Find-Element $TriggerName $button -Visible
            if ($visibleTrigger -and $visibleTrigger.Current.IsEnabled) { return $visibleTrigger }
            if ($Reveal) { & $Reveal }
        })
    } catch {
        $trigger = Find-Element $TriggerName $button
        throw "$_ Trigger=$($trigger.Current.Name) Enabled=$($trigger.Current.IsEnabled) Offscreen=$($trigger.Current.IsOffscreen) Bounds=$($trigger.Current.BoundingRectangle)"
    }
    if ($TriggerName -eq 'Tab menu' -and $Submenu -eq 'Move all terminal tabs to another window') { Expand-TabCategory 'Window' }
    if ($Submenu) {
        $category = Wait-Until "'$Submenu' submenu" { Find-Element $Submenu $menu -Visible:$VisibleItem }
        $category.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    }
    try { Wait-Until "'$Name' in '$TriggerName'" {
        $item = Find-Element $Name $menu -Visible:$VisibleItem
        if ($item -and ($AllowDisabled -or $item.Current.IsEnabled)) { $item }
    } } catch {
        $item = Find-Element $Name $menu
        $category = if ($Submenu) { Find-Element $Submenu $menu }
        $trigger = Find-Element $TriggerName $button
        throw "$_ Item=$($item.Current.Name) Enabled=$($item.Current.IsEnabled) Offscreen=$($item.Current.IsOffscreen) Bounds=$($item.Current.BoundingRectangle) Submenu=$($category.Current.Name) Menu trigger enabled=$($trigger.Current.IsEnabled)"
    }
}
function Get-NativePaneAction([string]$Group, [string]$Name) {
    $category = Get-NativeMenuAction 'Tab menu' $Group -Submenu 'Panes'
    $category.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    Wait-Until "'$Name' in Panes > $Group" {
        $item = Find-Element $Name ([System.Windows.Automation.ControlType]::MenuItem)
        if ($item -and $item.Current.IsEnabled) { $item }
    }
}
function Get-PaneLayoutAction([string]$Name) {
    $kind = [System.Windows.Automation.ControlType]::Button
    if (Find-Element 'Pane layout' $kind -Visible) {
        return Get-NativeMenuAction 'Pane layout' $Name
    }
    if (Find-Element 'Terminal tools' $kind -Visible) {
        return Get-NativeMenuAction 'Terminal tools' $Name -Submenu 'Pane layout'
    }
    Get-NativePaneAction 'Pane layout' $Name
}
function Get-SftpFolderAction([string]$Name, [switch]$Comparison, [switch]$AllowDisabled) {
    $submenu = if ($Comparison) { 'Compare folders' }
    Get-NativeMenuAction 'More folder actions' $Name -Submenu $submenu -AllowDisabled:$AllowDisabled
}
function Invoke-SftpFolderAction([string]$Name, [switch]$Comparison) {
    Invoke-Button (Get-SftpFolderAction $Name -Comparison:$Comparison)
}
function Get-SftpEntryAction([string]$Name, [switch]$AllowDisabled) {
    Get-NativeMenuAction 'Selected entry actions' $Name -AllowDisabled:$AllowDisabled
}
function Invoke-SftpEntryAction([string]$Name) {
    # Every entry has Properties. If WinUI loses the first click during a
    # selection change, reopen only the flyout and invoke the action once.
    Invoke-NativeFlyoutAction 'Selected entry actions' $Name ('Properties' + [char]0x2026)
}
function Invoke-NativeMenuAction([string]$Trigger, [string]$Name, [string]$Submenu) {
    Invoke-Button (Get-NativeMenuAction $Trigger $Name -Submenu $Submenu)
}
function Find-NativeVerticalScroll($Element) {
    $walker = [System.Windows.Automation.TreeWalker]::RawViewWalker
    $parent = $walker.GetParent($Element)
    while ($parent -and $parent.Current.ProcessId -eq $app.Id) {
        $pattern = $null
        if ($parent.TryGetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern, [ref]$pattern) -and
            $pattern.Current.VerticallyScrollable) {
            return $pattern
        }
        $parent = $walker.GetParent($parent)
    }
}
function Move-NativeControlIntoView($Element, [hashtable]$Search, [switch]$HalfPage) {
    try {
        if (!$Element -or !$Element.Current.IsEnabled -or !$Element.Current.IsOffscreen) { return }
        if (!$Search.scroll -or !$Search.scroll.Current.VerticallyScrollable) {
            $Search.scroll = Find-NativeVerticalScroll $Element
            # WinUI can expose a new control before arranging its scroll viewport.
            if ($Search.scroll -and $Search.scroll.Current.VerticalScrollPercent -gt 0) {
                $Search.scroll.SetScrollPercent(-1, 0)
            }
        } elseif ($Search.scroll.Current.VerticalScrollPercent -lt 100) {
            $view = $Search.scroll.Current.VerticalViewSize
            if ($HalfPage -and $view -gt 0 -and $view -lt 100) {
                # View size is relative to all content. Scroll percent is
                # relative to the scrollable portion, excluding the viewport.
                $step = 50.0 * $view / (100.0 - $view)
                $Search.scroll.SetScrollPercent(-1, [Math]::Min(100.0, $Search.scroll.Current.VerticalScrollPercent + $step))
            } else {
                $Search.scroll.Scroll([System.Windows.Automation.ScrollAmount]::NoAmount,
                    [System.Windows.Automation.ScrollAmount]::SmallIncrement)
            }
        }
    } catch {
        # A layout change can remove the scroll range between checking the
        # pattern and moving it. Reacquire it on the caller's next bounded poll.
        if ($_.Exception.GetBaseException() -isnot [System.InvalidOperationException] -and
            !(Test-RetiredNativeProvider $_)) { throw }
        $Search.scroll = $null
    }
}
function Set-NativeTerminalScroll([string]$Label, [double]$Percent, [string]$Marker) {
    $title = 'Terminal ' + [char]0xb7 + " $Label"
    $type = [System.Windows.Automation.ControlType]::Document
    $null = Wait-Until "terminal '$Label' to show '$Marker' at $Percent%" {
        try {
            # Returning from a drawer or analysis can retire the document
            # between lookup, scroll and verification. Reacquire it each time.
            $document = Find-Element $title $type
            if (!$document) { return }
            $scroll = $document.GetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern)
            $scroll.SetScrollPercent([System.Windows.Automation.ScrollPattern]::NoScroll, $Percent)
            $text = $document.GetCurrentPattern([System.Windows.Automation.TextPattern]::Pattern)
            $ranges = $text.GetVisibleRanges()
            $ranges.Length -gt 0 -and $ranges[0].GetText(-1).Contains($Marker)
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}
function Select-NativeTerminalText([string]$Label, [string]$Text) {
    $document = [System.Windows.Automation.ControlType]::Document
    $pattern = [System.Windows.Automation.TextPattern]::Pattern
    $title = 'Terminal ' + [char]0xb7 + " $Label"
    $request = @{ sent = $false }
    $null = Wait-Until "terminal '$Label' to select '$Text'" {
        try {
            $surface = Find-Element $title $document
            if (!$surface) { return }
            $provider = $surface.GetCurrentPattern($pattern)
            if ($request.sent) {
                $selected = @($provider.GetSelection() | ForEach-Object { $_.GetText(-1) })
                if (($selected -join '') -ceq $Text) { return $true }
            }
            # Ranges belong to one frame. A redraw can invalidate the range
            # before Select, or the posted request before the UI applies it.
            $range = $provider.DocumentRange.FindText($Text, $false, $false)
            if ($range) {
                $range.Select()
                $request.sent = $true
            }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
            # Get a fresh provider and range on the next bounded poll.
        }
    }
}
function Select-NativeComboItem([string]$Selector, [string]$Name, [switch]$Close) {
    $combo = [System.Windows.Automation.ControlType]::ComboBox
    $item = [System.Windows.Automation.ControlType]::ListItem
    $expand = [System.Windows.Automation.ExpandCollapsePattern]::Pattern
    $select = [System.Windows.Automation.SelectionItemPattern]::Pattern
    $search = @{ scroll = $null; opened = [Diagnostics.Stopwatch]::new()
        retried = 0; revealed = $false; next = 0.0; scanned = 0; last = 'waiting for control' }
    $probe = {
        try {
            $control = Find-Element $Selector $combo
            if (!$control) { $search.last = 'control missing'; return }
            if (!$control.Current.IsEnabled) { $search.last = 'control disabled'; return }
            $popup = $control.GetCurrentPattern($expand)
            if ($popup.Current.ExpandCollapseState -eq 'Collapsed') {
                if ($control.Current.IsOffscreen) {
                    $search.last = 'revealing control'
                    Move-NativeControlIntoView $control $search
                    return
                }
                $search.last = 'expanding'
                $popup.Expand()
                $search.opened.Restart()
                $search.revealed = $false
                $search.next = 0.0
                $search.scanned = 0
                return
            }
            # The popup can cover its own trigger. Moving the outer drawer
            # at this point can dismiss the very list we are waiting for.
            if (!$search.opened.IsRunning) { $search.opened.Start() }
            $choice = Find-Element $Name $item -Visible
            if ($choice) {
                if (!$choice.Current.IsEnabled) { $search.last = 'item disabled'; return }
                $choice.GetCurrentPattern($select).Select()
                return $true
            }
            $search.last = 'expanded without visible item'
            if (!$search.revealed -and $search.opened.ElapsedMilliseconds -ge 300) {
                $hidden = Find-Element $Name $item
                $scrollItem = $null
                if ($hidden -and $hidden.Current.IsOffscreen -and
                    $hidden.TryGetCurrentPattern([System.Windows.Automation.ScrollItemPattern]::Pattern, [ref]$scrollItem)) {
                    $search.revealed = $true
                    $scrollItem.ScrollIntoView()
                    return
                }
            }
            # In long WinUI lists the requested row may not have an automation
            # peer yet. Page the popup itself and let the next probe find it.
            $elapsed = $search.opened.ElapsedMilliseconds
            if ($elapsed -ge 300 -and $search.next -le 100 -and $elapsed -ge $search.scanned + 150) {
                $list = $null
                if ($control.TryGetCurrentPattern([System.Windows.Automation.ScrollPattern]::Pattern, [ref]$list) -and
                    $list.Current.VerticallyScrollable) {
                    $list.SetScrollPercent([System.Windows.Automation.ScrollPattern]::NoScroll, $search.next)
                    $step = [Math]::Max(1.0, $list.Current.VerticalViewSize * 0.8)
                    $search.next = if ($search.next -eq 100) { 101 } else { [Math]::Min(100.0, $search.next + $step) }
                    $search.scanned = $elapsed
                    return
                }
            }
            # Rapid successive selections can leave WinUI reporting Expanded
            # with no popup. Reopen only before a selection is dispatched.
            if ($search.retried -lt 2 -and $elapsed -ge 1500 -and $elapsed -ge $search.scanned + 300) {
                $search.retried++
                $search.scroll = $null
                $search.opened.Restart()
                $popup.Collapse()
            }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
            $search.last = 'control replaced during layout'
            $search.scroll = $null
        }
    }
    try {
        # At high DPI a virtualized timeline can take more than 15 seconds
        # to page to its final interval. Keep the exact visible-item check.
        $null = Wait-Until "select '$Name' in '$Selector'" $probe 45
    } catch {
        throw "$_ Last state=$($search.last). Reopens=$($search.retried). Scrolled to $($search.next). Revealed=$($search.revealed)."
    }
    if ($Close) {
        $null = Wait-Until "'$Selector' dropdown to close" {
            try {
                $control = Find-Element $Selector $combo
                if (!$control) { return }
                $popup = $control.GetCurrentPattern($expand)
                if ($popup.Current.ExpandCollapseState -eq 'Collapsed') { return $true }
                $popup.Collapse()
            } catch [System.Windows.Automation.ElementNotAvailableException] {
                # Selecting an item can rebuild the control before the popup closes.
            }
        }
    }
}
function Get-ScrollableMenuAction([string]$TriggerName, [string]$Name, [switch]$VisibleItem, [switch]$AllowDisabled, [switch]$HalfPage) {
    $button = [System.Windows.Automation.ControlType]::Button
    $search = @{ scroll = $null }
    Get-NativeMenuAction $TriggerName $Name -VisibleItem:$VisibleItem -AllowDisabled:$AllowDisabled -Reveal {
        Move-NativeControlIntoView (Find-Element $TriggerName $button) $search -HalfPage:$HalfPage
    }
}
function Get-RunAction([string]$Name) {
    # A cancelled file picker can vanish before the app clears its export flag.
    # An open flyout may still show the disabled item from that earlier state.
    Wait-Until "enabled '$Name' in 'Run actions'" {
        $item = Get-ScrollableMenuAction 'Run actions' $Name -VisibleItem -AllowDisabled
        if ($item.Current.IsEnabled) { return $item }
        Close-NativeMenu $Name
    }
}
function Invoke-RunAction([string]$Name) {
    Invoke-Button (Get-RunAction $Name)
    $menu = [System.Windows.Automation.ControlType]::MenuItem
    $alwaysPresent = 'Compare results' + [char]0x2026
    $null = Wait-Until "the run actions flyout closes after '$Name'" {
        !(Find-Element $alwaysPresent $menu -Visible)
    }
}
function Close-NativeMenu([string]$ItemName) {
    $null = Press-FocusedKey 27
    $null = Wait-Until 'menu closes after Escape' {
        !(Find-Element $ItemName ([System.Windows.Automation.ControlType]::MenuItem) -Visible)
    }
}
function Wait-CheckBox([string]$Name, [System.Windows.Automation.ToggleState]$State) {
    Wait-Until "enabled checkbox '$Name' in state $State" {
        $element = Find-Element $Name ([System.Windows.Automation.ControlType]::CheckBox)
        if ($element -and $element.Current.IsEnabled) {
            $pattern = $element.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
            if ($pattern.Current.ToggleState -eq $State) { $pattern }
        }
    }
}
function Get-NativeExpanderElement([string]$Name) {
    $label = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::NameProperty, $Name)
    $expandable = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::IsExpandCollapsePatternAvailableProperty, $true)
    $query = [System.Windows.Automation.AndCondition]::new($label, $expandable)
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $query)
}
function Get-NativeExpander([string]$Name) {
    $element = Get-NativeExpanderElement $Name
    if ($element -and $element.Current.IsEnabled) {
        $element.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern)
    }
}
function Set-NativeExpansion([string]$Name, [bool]$Expanded) {
    $expected = if ($Expanded) { 'Expanded' } else { 'Collapsed' }
    $null = Wait-Until "'$Name' is $expected" {
        $options = Get-NativeExpander $Name
        if (!$options) { return }
        $state = $options.Current.ExpandCollapseState
        if ($state -eq $expected) { return $true }
        if ($Expanded) { $options.Expand() } else { $options.Collapse() }
    }
}
function Get-NativeTextLabels {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $kind = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, [System.Windows.Automation.ControlType]::Text)
    foreach ($item in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $kind)) {
        $item.Current.Name
    }
}
function Test-TransferDestination([string]$Path) {
    $prefix = 'Windows ' + [char]0xb7 + ' '
    foreach ($name in Get-NativeTextLabels) {
        if ($name.StartsWith($prefix, [StringComparison]::Ordinal) -and
            [FixtureDialog]::SameDestination($Path, $name.Substring($prefix.Length))) {
            return $true
        }
    }
}
function Get-SftpOptionsExpander {
    Get-NativeExpander 'File options'
}
function Set-SftpOptionsExpansion([bool]$Expanded) {
    Set-NativeExpansion 'File options' $Expanded
}
function Enable-SftpFileOption([string]$Name) {
    Set-SftpOptionsExpansion $true
    (Wait-CheckBox $Name ([System.Windows.Automation.ToggleState]::Off)).Toggle()
    $null = Wait-CheckBox $Name ([System.Windows.Automation.ToggleState]::On)
    Set-SftpOptionsExpansion $false
}
function Send-NavigationButton([ValidateSet('Back','Forward')][string]$Direction, [IntPtr]$Target = $window) {
    # WM_APPCOMMAND with FAPPCOMMAND_MOUSE, targeted at the test HWND.
    $command = if ($Direction -eq 'Back') { 0x8001 } else { 0x8002 }
    if (![FixtureMessages]::PostMessage($Target, 0x319, [UIntPtr]::Zero, [IntPtr]($command -shl 16))) {
        throw "Could not post mouse $Direction to the fixture window"
    }
}
function Post-Key([uint32]$Message, [uint32]$Key) {
    # Address this process's window. This never types into the foreground application.
    if (-not [FixtureMessages]::PostKey($window, $Message, $Key)) {
        throw "Could not post key event to the fixture window"
    }
}
function Press-Key([uint32]$Key) {
    Post-Key 0x100 $Key
    Post-Key 0x101 $Key
}
function Wait-SftpSearchFocus([string]$Description = 'focused recursive filename field') {
    $edit = [System.Windows.Automation.ControlType]::Edit
    try {
        Wait-Until $Description {
            $field = Find-Element 'Filename contains' $edit
            if ($field -and $field.Current.HasKeyboardFocus) { $field }
        }
    } catch {
        $failure = $_
        $field = Find-Element 'Filename contains' $edit
        $state = if ($field) {
            "enabled=$($field.Current.IsEnabled), offscreen=$($field.Current.IsOffscreen), bounds=$($field.Current.BoundingRectangle)"
        } else { 'field not found' }
        $focused = [System.Windows.Automation.AutomationElement]::FocusedElement
        $focus = if ($focused -and $focused.Current.ProcessId -eq $app.Id) {
            "$($focused.Current.ClassName) '$($focused.Current.Name)'"
        } else { 'outside the fixture window' }
        $search = $null -ne (Find-Element 'SFTP search actions')
        throw "$($failure.Exception.Message). Search visible to UIA=$search. Field: $state. Focus: $focus"
    }
}
function Press-FocusedKey([uint32]$Key) {
    # WinUI routes ordinary typing through the focused child HWND. Inspect the
    # fixture's own thread and keep both messages addressed to that process.
    $target = Wait-Until 'focused input HWND owned by the fixture' {
        $hwnd = [FixtureMessages]::FocusedWindow($window, $app.Id)
        if ($hwnd -ne [IntPtr]::Zero) { $hwnd }
    }
    foreach ($message in 0x100,0x101) {
        if (![FixtureMessages]::PostKey($target, $message, $Key)) { throw "Could not post $Key to HWND $target" }
    }
    return $target
}
function Test-RetiredNativeProvider($Failure) {
    $cause = $Failure.Exception.GetBaseException()
    $cause -is [System.Windows.Automation.ElementNotAvailableException] -or
        ($cause -is [Runtime.InteropServices.COMException] -and $cause.HResult -eq -2147467259) # E_FAIL
}
function Wait-PickerEditor([string]$Label, [string]$Action) {
    $type = [System.Windows.Automation.ControlType]::Edit
    try {
        return Wait-Until "$Action to focus '$Label'" {
            try {
                $entry = Find-Element $Label $type
                if ($entry -and $entry.Current.HasKeyboardFocus) { $entry }
            } catch {
                if (!(Test-RetiredNativeProvider $_)) { throw }
            }
        }
    } catch {
        $failure = $_
        $mounted = '(unavailable)'
        $focus = '(unavailable)'
        try {
            $mounted = $null -ne (Find-Element $Label $type)
            $focused = [System.Windows.Automation.AutomationElement]::FocusedElement
            $focus = if ($focused -and $focused.Current.ProcessId -eq $app.Id) { $focused.Current.Name } else { '(outside fixture)' }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
        throw "$failure Search edit mounted: $mounted. Foreground HWND: $([FixtureMessages]::GetForegroundWindow()), fixture HWND: $window. Focus: $focus"
    }
}
function Open-Palette([string]$Command) {
    Press-Key 0x76 # F7 in the fixture's keymap
    Wait-PickerEditor 'Search commands' "F7 for '$Command'"
}
function Open-PickerAfterDialog([string]$Name, [uint32]$Key) {
    $edit = [System.Windows.Automation.ControlType]::Edit
    $retry = [Diagnostics.Stopwatch]::StartNew()
    Press-Key $Key
    Wait-Until "open '$Name' after the dialog closes" {
        $item = Find-Element $Name $edit
        if ($item) {
            if ($item.Current.HasKeyboardFocus) { return $item }
        } elseif ($retry.ElapsedMilliseconds -ge 300) {
            # The disappearing Close button can precede WinUI's Closed notification.
            Press-Key $Key
            $retry.Restart()
        }
    }
}
function Run-PaletteAfterDialog([string]$Command) {
    $field = Open-PickerAfterDialog 'Search commands' 0x76
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Command)
    Invoke-PaletteResult $Command
}
function Run-Palette([string]$Command, [switch]$Enter) {
    $field = Open-Palette $Command
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Command)
    Invoke-PaletteResult $Command -Enter:$Enter
}
function Invoke-PaletteResult([string]$Command, [switch]$Enter) {
    # UI Automation can expose the button name while WinUI is replacing its
    # provider after filtering. Reacquire the row until it is invokable.
    $null = Wait-Until "invoke palette command '$Command'" {
        try {
            $row = Find-Element $Command ([System.Windows.Automation.ControlType]::Button)
            $provider = $null
            if ($row -and $row.Current.IsEnabled -and
                $row.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$provider)) {
                if ($Enter) { Press-Key 13 } else { $provider.Invoke() }
                return $true
            }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
    $null = Wait-Until "command palette to close after '$Command'" { !(Find-Element 'Search commands') }
}
function Wait-Focus([int]$Pane) {
    try {
        $null = Wait-Until "pane $Pane to receive focus" {
            $active = @((Control @('list')).sessions | Where-Object active)
            $active.Count -eq 1 -and $active[0].id -eq $Pane
        }
    } catch {
        throw "$_ Current panes: $((Control @('list')).sessions | Select-Object id,label,title,active,visible | ConvertTo-Json -Compress)"
    }
}
function Open-PanePicker([string]$Query) {
    Invoke-TabMenuAction ('Find pane' + [char]0x2026 + '    Ctrl+Shift+P') -Submenu 'Find'
    Wait-PickerEditor 'Find pane' "the tab menu item for '$Query'"
}
function Open-PickerQuery([string]$Query) {
    Write-Output "Searching for $Query"
    $edit = Open-PanePicker $Query
    $edit.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue($Query)
}
function Get-PickerRows([string]$Pattern = 'Tab [0-9]+ / pane [0-9]+') {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $buttons = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty,
        [System.Windows.Automation.ControlType]::Button)
    $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $buttons) |
        ForEach-Object { $_.Current.Name } | Where-Object { $_ -match $Pattern }
}
function Picker-Query([string]$Query) {
    Open-PickerQuery $Query
    try {
        $null = Wait-Until "a single rendered result matching '$Query'" {
            $rows = @(Get-PickerRows)
            $rows.Count -eq 1 -and $rows[0].IndexOf($Query, [StringComparison]::OrdinalIgnoreCase) -ge 0
        }
    } catch {
        throw "$_ Search results: [$((Get-PickerRows) -join ' | ')]"
    }
}
