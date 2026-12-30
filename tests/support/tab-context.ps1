Add-Type @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class TabContextPointer {
    [StructLayout(LayoutKind.Sequential)] public struct Point { public int X, Y; }
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr hwnd, uint flag);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPhysicalPoint(Point point);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] static extern int GetClassName(IntPtr window, StringBuilder name, int capacity);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr window, out uint process);
    [DllImport("user32.dll")] public static extern bool GetPhysicalCursorPos(out Point point);
    [DllImport("user32.dll")] public static extern bool SetPhysicalCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern void mouse_event(uint flags, uint x, uint y, uint data, UIntPtr extra);
    static bool IsClientTarget(IntPtr root, Point point) {
        var target = WindowFromPhysicalPoint(point);
        if (GetAncestor(target, 2) != root) return false;
        var name = new StringBuilder(256);
        return GetClassName(target, name, name.Capacity) > 0 && name.ToString() != "InputNonClientPointerSource";
    }
    public static bool LeaveSidebarHover(IntPtr root, Point target, Point away) {
        // A previous row's tooltip can cover this row indefinitely while
        // the pointer stays on its owner. Move within the fixture, never
        // click through a popup or dismiss another application's window.
        var hit = WindowFromPhysicalPoint(target);
        uint hitPid, rootPid;
        Point cursor;
        var name = new StringBuilder(256);
        if (GetWindowThreadProcessId(hit, out hitPid) == 0 ||
            GetWindowThreadProcessId(root, out rootPid) == 0 || hitPid != rootPid ||
            GetClassName(hit, name, name.Capacity) == 0 ||
            name.ToString() != "Microsoft.UI.Content.PopupWindowSiteBridge" ||
            !GetPhysicalCursorPos(out cursor) || !IsClientTarget(root, cursor) ||
            !IsClientTarget(root, away)) return false;
        return SetPhysicalCursorPos(away.X, away.Y);
    }
    public static string DescribeHit(Point point) {
        var hit = WindowFromPhysicalPoint(point);
        var root = GetAncestor(hit, 2);
        uint process;
        GetWindowThreadProcessId(root, out process);
        var name = new StringBuilder(256);
        GetClassName(hit, name, name.Capacity);
        return hit + " " + name + " root=" + root + " pid=" + process;
    }
    public static bool RightClick(IntPtr root, Point point) {
        Point current;
        if (!IsClientTarget(root, point) || !SetPhysicalCursorPos(point.X, point.Y) ||
            !GetPhysicalCursorPos(out current) || current.X != point.X || current.Y != point.Y ||
            !IsClientTarget(root, current))
            return false;
        mouse_event(8, 0, 0, 0, UIntPtr.Zero);
        mouse_event(16, 0, 0, 0, UIntPtr.Zero);
        return true;
    }
}
'@

# The loopback SSH fixture echoes these bytes back to the terminal.
function Report-TabFolder([int]$Pane, [string]$Uri, [string]$Marker) {
    $report = [string][char]27 + ']7;' + $Uri + [char]7 + $Marker + [char]13 + [char]10
    $bytes = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($report))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$bytes)
    $null = Control @('wait-for-text','--pane',"$Pane",'--timeout','15',$Marker)
}

function Open-Context([string]$Title, [string]$Action, [switch]$SidebarButton) {
    $tab = if ($SidebarButton) { [System.Windows.Automation.ControlType]::Button } else { [System.Windows.Automation.ControlType]::TabItem }
    $menu = [System.Windows.Automation.ControlType]::MenuItem
    $header = Wait-Until "visible tab '$Title'" { Find-Element $Title $tab -Visible }
    $bounds = $header.Current.BoundingRectangle
    $point = New-Object TabContextPointer+Point
    $point.X = [int]($bounds.Left + $bounds.Width * 0.35)
    $point.Y = [int]($bounds.Top + $bounds.Height / 2)
    $previous = New-Object TabContextPointer+Point
    $savedCursor = [TabContextPointer]::GetPhysicalCursorPos([ref]$previous)
    $priorHit = [TabContextPointer]::DescribeHit($point)
    # A pin can update the accessible name before WinUI moves the header
    # and dismisses the old flyout. Require two matching layout samples.
    $layout = @{ Bounds = $null; Header = ''; Away = $null }
    $tabItems = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $tab)
    try {
        $open = {
            try {
                $currentHeader = Find-Element $Title $tab -Visible
                if (!$currentHeader -or (Find-Element 'Close tab' $menu -Visible) -or
                    ($SidebarButton -and (Find-Element 'Show pane alerts' $menu -Visible))) {
                    $layout.Bounds = $null
                    return
                }
                $currentBounds = $currentHeader.Current.BoundingRectangle
            } catch {
                if (!(Test-RetiredNativeProvider $_)) { throw }
                $layout.Bounds = $null
                return
            }
            if ($currentBounds.IsEmpty -or !$currentBounds.Equals($layout.Bounds)) {
                $layout.Bounds = $currentBounds
                return
            }
            $point.X = [int]($currentBounds.Left + $currentBounds.Width * 0.35)
            $point.Y = [int]($currentBounds.Top + $currentBounds.Height / 2)
            # FromPoint can only see the WinUI bridge. Require one header at the
            # physical click point and refuse overlapping tabs during a reorder.
            try {
                $pt = [System.Windows.Point]::new($point.X, $point.Y)
                $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
                $hits = @(foreach ($item in $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $tabItems)) {
                    if (!$item.Current.IsOffscreen -and $item.Current.BoundingRectangle.Contains($pt)) {
                        $item.Current.Name
                    }
                })
                $layout.Header = $hits -join ' / '
                if ($hits.Count -ne 1 -or $hits[0] -cne $Title) {
                    $layout.Bounds = $null
                    return
                }
            } catch {
                if (!(Test-RetiredNativeProvider $_)) { throw }
                return
            }
            if ([TabContextPointer]::RightClick($window, $point)) { return $true }
            if ($SidebarButton -and $savedCursor -and !$layout.Away -and [FixtureMessages]::HasForegroundInput($window)) {
                $client = $root.Current.BoundingRectangle
                $away = New-Object TabContextPointer+Point
                $away.X = [int]($client.Left + $client.Width * 0.75)
                $away.Y = [int]($client.Top + $client.Height / 2)
                if ([TabContextPointer]::LeaveSidebarHover($window, $point, $away)) {
                    $layout.Away = $away
                    $layout.Bounds = $null
                }
            }
            return $false
        }
        $null = Wait-Until "right-click on '$Title' reaches the fixture client area" $open
        $layout.Bounds = $null
        $layout.Retry = $SidebarButton -and $Title.StartsWith('Sidebar pane ', [StringComparison]::Ordinal)
        $elapsed = [Diagnostics.Stopwatch]::StartNew()
        $visibleMenu = [System.Windows.Automation.AndCondition]::new(
            [System.Windows.Automation.PropertyCondition]::new(
                [System.Windows.Automation.AutomationElement]::ControlTypeProperty, $menu),
            [System.Windows.Automation.PropertyCondition]::new(
                [System.Windows.Automation.AutomationElement]::IsOffscreenProperty, $false))
        Wait-Until "tab context menu item '$Action'" {
            try {
                $item = Find-Element $Action $menu -Visible
                if ($item) { return $item }
                if (!$layout.Retry) { return }
                # WinUI can consume a second right-click while dismissing the
                # previous flyout. Retry only the opening gesture, once. Any
                # visible menu means the gesture worked, even if an item is missing.
                if (Find-NativeFixtureElement $visibleMenu) {
                    $layout.Retry = $false
                    return
                }
                if ($elapsed.ElapsedMilliseconds -lt 1000) { return }
                $cursor = New-Object TabContextPointer+Point
                if (![FixtureMessages]::HasForegroundInput($window) -or
                    ![TabContextPointer]::GetPhysicalCursorPos([ref]$cursor) -or
                    $cursor.X -ne $point.X -or $cursor.Y -ne $point.Y) {
                    $layout.Retry = $false
                    return
                }
                if (& $open) { $layout.Retry = $false }
            } catch {
                if (!(Test-RetiredNativeProvider $_)) { throw }
            }
        }
    } catch {
        $failure = $_
        $roots = [System.Windows.Automation.AutomationElement]::RootElement
        $owner = [System.Windows.Automation.PropertyCondition]::new(
            [System.Windows.Automation.AutomationElement]::ProcessIdProperty, $app.Id)
        $names = foreach ($root in $roots.FindAll([System.Windows.Automation.TreeScope]::Children, $owner)) {
            $root.FindAll([System.Windows.Automation.TreeScope]::Descendants,
                [System.Windows.Automation.Condition]::TrueCondition) |
                ForEach-Object { "$($_.Current.LocalizedControlType): $($_.Current.Name)" }
        }
        throw "$failure Point: $($point.X),$($point.Y). Header: $($layout.Header). Foreground: $([FixtureMessages]::GetForegroundWindow()). Hit: $priorHit -> $([TabContextPointer]::DescribeHit($point)). Fixture: $window PID=$($app.Id). Controls: $($names -join ' | ')."
    } finally {
        $current = New-Object TabContextPointer+Point
        if ($savedCursor -and [TabContextPointer]::GetPhysicalCursorPos([ref]$current) -and
            (($current.X -eq $point.X -and $current.Y -eq $point.Y) -or
             ($layout.Away -and $current.X -eq $layout.Away.X -and $current.Y -eq $layout.Away.Y))) {
            $null = [TabContextPointer]::SetPhysicalCursorPos($previous.X, $previous.Y)
        }
    }
}
