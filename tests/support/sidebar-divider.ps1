# Both native sidebar tests restrict physical pointer motion to their own window.
. (Join-Path $PSScriptRoot 'cursor-cell.ps1')

Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class SidebarInput {
    [StructLayout(LayoutKind.Sequential)] public struct Point { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)]
    struct Mouse { public int X, Y; public uint Data, Flags, Time; public UIntPtr Extra; }
    [StructLayout(LayoutKind.Sequential)]
    struct Input { public uint Kind; public Mouse Mouse; }
    [DllImport("user32.dll")] static extern bool GetPhysicalCursorPos(out Point point);
    [DllImport("user32.dll")] public static extern bool SetPhysicalCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPhysicalPoint(Point point);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr window, uint flag);
    [DllImport("user32.dll", ExactSpelling = true)] static extern uint SendInput(uint count, ref Input input, int size);
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [StructLayout(LayoutKind.Sequential)]
    struct Rect { public int Left, Top, Right, Bottom; }
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr window, out Rect rect);
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr window, out Rect rect);

    public static int ClientWidth(IntPtr window) {
        IntPtr prior = SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            Rect rect;
            if (!GetClientRect(window, out rect)) throw new InvalidOperationException("GetClientRect failed");
            return rect.Right - rect.Left;
        } finally { SetThreadDpiAwarenessContext(prior); }
    }
    [DllImport("user32.dll")] static extern bool SetWindowPos(IntPtr window, IntPtr after, int x, int y, int width, int height, uint flags);

    public static bool SetWidth(IntPtr window, int width) {
        IntPtr prior = SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            Rect rect;
            return GetWindowRect(window, out rect) &&
                SetWindowPos(window, IntPtr.Zero, 0, 0, width, rect.Bottom - rect.Top, 0x16);
        } finally { SetThreadDpiAwarenessContext(prior); }
    }

    [StructLayout(LayoutKind.Sequential)]
    struct Cursor { public int Size, Flags; public IntPtr Handle; public Point Position; }
    [DllImport("user32.dll")] static extern bool GetCursorInfo(ref Cursor info);
    [DllImport("user32.dll", ExactSpelling = true)] static extern IntPtr LoadCursorW(IntPtr instance, IntPtr id);

    public static bool ResizeCursor() {
        var cursor = new Cursor { Size = Marshal.SizeOf(typeof(Cursor)) };
        return GetCursorInfo(ref cursor) && cursor.Handle == LoadCursorW(IntPtr.Zero, new IntPtr(32644));
    }

    public static Point Position() {
        Point point;
        if (!GetPhysicalCursorPos(out point)) throw new InvalidOperationException("GetPhysicalCursorPos failed");
        return point;
    }
    public static bool MoveInWindow(IntPtr window, int x, int y) {
        IntPtr prior = SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            var point = new Point { X = x, Y = y };
            if (GetAncestor(WindowFromPhysicalPoint(point), 2) != window) return false;
            int left = GetSystemMetrics(76), top = GetSystemMetrics(77);
            int width = GetSystemMetrics(78), height = GetSystemMetrics(79);
            if (x < left || y < top || x >= left + width || y >= top + height) return false;
            var input = new Input { Mouse = new Mouse {
                X = (int)((2L * (x - left) + 1) * 32768 / width),
                Y = (int)((2L * (y - top) + 1) * 32768 / height),
                Flags = 0xe001, // MOVE | MOVE_NOCOALESCE | VIRTUALDESK | ABSOLUTE
            }};
            return SendInput(1, ref input, Marshal.SizeOf(typeof(Input))) == 1;
        } finally { SetThreadDpiAwarenessContext(prior); }
    }
    public static bool Left(bool down) {
        var input = new Input { Mouse = new Mouse { Flags = down ? 2u : 4u } };
        return SendInput(1, ref input, Marshal.SizeOf(typeof(Input))) == 1;
    }
}
"@

function Resize-SidebarFixture([double]$Dip) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $pixels = [int][Math]::Round($Dip * $scale)
    if (![SidebarInput]::SetWidth($window, $pixels)) { throw 'Unable to size the fixture window' }
    $resize = @{ InRange = $false }
    try {
        $null = Wait-Until "fixture window near $Dip DIPs" {
            if ([Math]::Abs($root.Current.BoundingRectangle.Width - $pixels) -lt (40 * $scale)) {
                if ($resize.InRange) { return $true }
                $resize.InRange = $true
                return
            }
            # Restoring and launching the window can apply its startup size after the first request.
            $resize.InRange = $false
            if (![SidebarInput]::SetWidth($window, $pixels)) { throw 'Unable to size the fixture window' }
        }
    } catch {
        throw "$_ DPI scale $scale, expected $pixels pixels, measured $($root.Current.BoundingRectangle.Width)."
    }
}
function Find-SidebarDivider([int]$x, [int]$y) {
    $width = [int][Math]::Round(28 * $scale)
    $pixels = [CursorCellProbe]::TryReadVisiblePixels($window, $x, $y, $width, 1)
    if (!$pixels) { return }
    $color = [Drawing.Color]::FromArgb(64, 65, 67).ToArgb()
    for ($i = 1; $i -lt ($pixels.Length - 1); $i++) {
        if ($pixels[$i-1] -eq $color -and $pixels[$i] -eq $color -and $pixels[$i+1] -eq $color) {
            return @{ X = $x + $i; Y = $y }
        }
    }
}
