[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
. (Join-Path $PSScriptRoot 'support/mixed-tab-layout.ps1')
. (Join-Path $PSScriptRoot 'support/cursor-cell.ps1')

Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class HealthSplitterInput {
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

function Start-HealthFixture([string]$LogName) {
    Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','86','--rows','20') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State $LogName)
}
function Resize-HealthFixture([double]$Dip) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $pixels = [int][Math]::Round($Dip * $scale)
    if (![HealthSplitterInput]::SetWidth($window, $pixels)) { throw 'Unable to size the fixture window' }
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
            if (![HealthSplitterInput]::SetWidth($window, $pixels)) { throw 'Unable to size the fixture window' }
        }
    } catch {
        throw "$_ DPI scale $scale, expected $pixels pixels, measured $($root.Current.BoundingRectangle.Width)."
    }
}
function Get-HealthWidth {
    $heading = Find-Element 'SSH Health panel'
    $close = Find-Element 'Close SSH Health' $button
    if ($heading -and $close) {
        ($close.Current.BoundingRectangle.Right - $heading.Current.BoundingRectangle.Left) / $scale + 20
    }
}
function Find-Divider {
    $heading = Find-Element 'SSH Health panel'
    if (!$heading) { return }
    $bounds = $heading.Current.BoundingRectangle
    $y = [int][Math]::Round($bounds.Bottom + 40 * $scale)
    $x = [int][Math]::Round($bounds.Left - 26 * $scale)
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
function Get-SavedWidth {
    (Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json).ssh_health_width
}
function Open-Health {
    Invoke-NativeMenuAction 'Tab menu' 'SSH Health'
    Wait-Until 'measurable SSH Health sidebar' { Get-HealthWidth }
}

$original = [HealthSplitterInput]::Position()
$pressed = $false
$app = $null
$settings = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
$settings | Add-Member -NotePropertyName font_family -NotePropertyValue Consolas
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($settings | ConvertTo-Json))
try {
    $app = Start-HealthFixture 'first-gui.log'
    $window = Wait-InputWindow
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Show-CursorWindow
    Resize-HealthFixture 860
    $initial = Open-Health

    # Change the on-disk settings after this window has loaded them.
    $external = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
    $external | Add-Member -NotePropertyName interaction -NotePropertyValue ([pscustomobject]@{
        copyOnSelect = $false
        futureSetting = 'keep this value'
    }) -Force
    [IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, ($external | ConvertTo-Json -Depth 8))

    $divider = Wait-Until 'visible native sidebar divider' { Find-Divider }
    $left = $divider.X + [int][Math]::Round(2 * $scale)
    $y = $divider.Y
    $target = $left - [int][Math]::Round(120 * $scale)
    $null = Wait-Until "horizontal resize cursor at ($left, $y)" {
        [HealthSplitterInput]::MoveInWindow($window, $left, $y) -and [HealthSplitterInput]::ResizeCursor()
    }
    if (![HealthSplitterInput]::Left($true)) { throw 'Unable to press the sidebar divider' }
    $pressed = $true
    Start-Sleep -Milliseconds 120
    if (![HealthSplitterInput]::MoveInWindow($window, $target, $y)) { throw 'Unable to drag within the fixture window' }
    try {
        $null = Wait-Until "sidebar grows by about 120 DIPs at scale $scale" {
            $width = Get-HealthWidth
            $width -and [Math]::Abs($width - $initial - 120) -lt 5
        }
    } catch {
        $point = [HealthSplitterInput]::Position()
        throw "$_ Initial width $initial, current $(Get-HealthWidth), cursor at ($($point.X), $($point.Y))."
    }
    if (Get-SavedWidth) { throw 'Live drag persisted the preference before release' }
    if (![HealthSplitterInput]::Left($false)) { throw 'Unable to release the sidebar divider' }
    $pressed = $false
    $saved = Wait-Until 'completed drag saves its width' { Get-SavedWidth }
    if ([Math]::Abs($saved - $initial - 120) -gt 5) { throw "Unexpected saved width $saved after dragging from $initial" }
    $afterDrag = Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json
    if ($afterDrag.interaction.copyOnSelect -ne $false -or
        $afterDrag.interaction.futureSetting -cne 'keep this value') {
        throw 'Resizing discarded settings written by another window'
    }

    $marker = 'shell-still-usable-with-wide-health/'
    $crlf = [string][char]13 + [char]10
    $payload = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes("$crlf$marker$crlf"))
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',$payload)
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','4',$marker)

    Resize-HealthFixture 660
    $null = Wait-Until 'sidebar temporarily shrinks in a narrow window' {
        $width = Get-HealthWidth
        $width -and $width -lt ($saved - 30)
    }
    if ((Get-SavedWidth) -ne $saved) { throw 'Window resize overwrote the preferred sidebar width' }

    Resize-HealthFixture 860
    $null = Wait-Until 'expanding the window restores the preferred width' {
        [Math]::Abs((Get-HealthWidth) - $saved) -lt 4
    }
    Close-FixtureApp $app
    $app = $null

    $app = Start-HealthFixture 'second-gui.log'
    $window = Wait-InputWindow
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $null = Wait-Until 'restarted control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-ssh-connected','--pane',"$remote",'--timeout','15')
    Show-CursorWindow
    Resize-HealthFixture 860
    Run-Palette 'SSH Health' -Enter
    $null = Wait-Until 'next launch restores the preferred width' {
        [Math]::Abs((Get-HealthWidth) - $saved) -lt 4
    }
    $menu = Find-Element 'SSH Health sidebar width' $button
    if (!$menu -or !$menu.Current.IsKeyboardFocusable) { throw 'The width menu is not keyboard focusable' }
    Invoke-NativeMenuAction 'SSH Health sidebar width' 'Widen sidebar'
    try {
        $wider = Wait-Until 'width menu changes the preference' {
            $width = Get-SavedWidth
            if ($width -gt $saved) { $width }
        }
    } catch {
        throw "$_ Last width $saved, displayed $(Get-HealthWidth), saved $(Get-SavedWidth)."
    }
    if ([Math]::Abs($wider - $saved - 64) -gt 1) { throw "Width menu moved from $saved to $wider" }
    $menuItems = [System.Windows.Automation.ControlType]::MenuItem
    $null = Wait-Until 'the widening menu has closed' { !(Find-Element 'Widen sidebar' $menuItems -Visible) }
    Invoke-Button (Get-NativeMenuAction 'SSH Health sidebar width' 'Reset sidebar width' -VisibleItem)
    $null = Wait-Until 'reset clears the saved override' { !(Get-SavedWidth) }
    try {
        $null = Wait-Until 'reset restores automatic sizing' {
            $clientDips = [HealthSplitterInput]::ClientWidth($window) / $scale
            $automatic = [Math]::Min(420.0, [Math]::Max(272.0, $clientDips * 0.34))
            [Math]::Abs((Get-HealthWidth) - $automatic) -lt 4
        }
    } catch {
        $clientDips = [HealthSplitterInput]::ClientWidth($window) / $scale
        throw "$_ Client width $clientDips DIPs, displayed $(Get-HealthWidth)."
    }
} catch {
    throw "$($_.Exception.Message)$([char]10)$($_.ScriptStackTrace)"
} finally {
    if ($pressed) { $null = [HealthSplitterInput]::Left($false) }
    $null = [HealthSplitterInput]::SetPhysicalCursorPos($original.X, $original.Y)
    if ($app) { Close-FixtureApp $app }
}
