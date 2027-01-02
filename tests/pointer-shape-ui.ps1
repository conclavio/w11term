[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
. (Join-Path $PSScriptRoot 'support/cursor-cell.ps1')
Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class PointerProbe {
    [StructLayout(LayoutKind.Sequential)] public struct Point { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)]
    struct CursorInfo { public int Size, Flags; public IntPtr Cursor; public Point Position; }
    [DllImport("user32.dll")] static extern bool GetCursorInfo(ref CursorInfo info);
    [DllImport("user32.dll", ExactSpelling = true)] static extern IntPtr LoadCursorW(IntPtr module, IntPtr resource);
    [DllImport("user32.dll")] static extern bool GetPhysicalCursorPos(out Point point);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPhysicalPoint(Point point);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr window, uint flag);
    [StructLayout(LayoutKind.Sequential)]
    struct MouseInput { public int X, Y; public uint Data, Flags, Time; public UIntPtr Extra; }
    [StructLayout(LayoutKind.Sequential)]
    struct Input { public uint Type; public MouseInput Mouse; }
    [DllImport("user32.dll", SetLastError = true)]
    static extern uint SendInput(uint count, ref Input input, int size);
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int index);
    [DllImport("user32.dll")] static extern IntPtr SetThreadDpiAwarenessContext(IntPtr context);
    [DllImport("user32.dll")] public static extern bool SetPhysicalCursorPos(int x, int y);
    public static Point Position() {
        Point point;
        if (!GetPhysicalCursorPos(out point)) throw new InvalidOperationException("GetPhysicalCursorPos failed");
        return point;
    }
    public static bool IsShape(int resource) {
        var info = new CursorInfo { Size = Marshal.SizeOf(typeof(CursorInfo)) };
        return GetCursorInfo(ref info) &&
               info.Cursor == LoadCursorW(IntPtr.Zero, new IntPtr(resource));
    }
    public static string Describe(int resource) {
        var info = new CursorInfo { Size = Marshal.SizeOf(typeof(CursorInfo)) };
        bool ok = GetCursorInfo(ref info);
        Point actual = Position();
        return String.Format("GetCursorInfo={0} cursor={1:x} expected={2:x} flags={3} at ({4},{5})", ok,
            info.Cursor.ToInt64(), LoadCursorW(IntPtr.Zero, new IntPtr(resource)).ToInt64(),
            info.Flags, actual.X, actual.Y);
    }
    public static bool MoveInWindow(IntPtr window, int x, int y) {
        IntPtr prior = SetThreadDpiAwarenessContext(new IntPtr(-4));
        try {
            var point = new Point { X = x, Y = y };
            if (GetAncestor(WindowFromPhysicalPoint(point), 2) != window) return false;
            int left = GetSystemMetrics(76), top = GetSystemMetrics(77);
            int width = GetSystemMetrics(78), height = GetSystemMetrics(79);
            if (x < left || y < top || x >= left + width || y >= top + height) return false;
            // Aim at the center of the target pixel, in absolute virtual-desktop coordinates.
            var input = new Input { Mouse = new MouseInput {
                X = (int)((2L * (x - left) + 1) * 32768 / width),
                Y = (int)((2L * (y - top) + 1) * 32768 / height),
                Flags = 0xe001, // MOVE | MOVE_NOCOALESCE | VIRTUALDESK | ABSOLUTE
            }};
            return SendInput(1, ref input, Marshal.SizeOf(typeof(Input))) == 1;
        } finally { SetThreadDpiAwarenessContext(prior); }
    }
}
'@
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
[IO.File]::WriteAllText($env:W11TERM_SETTINGS_PATH, '{"font_family":"Consolas","shortcuts":{"command_palette":"F7","split_right":"F8","focus_left":"F6","focus_right":"F9"}}')
$profiles = Join-Path $State 'profiles.json'
$esc = [string][char]27
$bell = [string][char]7

function Send-Vt([int]$Pane, [string]$Sequence) {
    $data = [Convert]::ToBase64String([Text.Encoding]::ASCII.GetBytes($Sequence))
    $null = Control @('send-text','--pane',"$Pane",'--no-paste','--base64',$data)
}
function Pane-Cell([int]$Pane, [string]$Marker) {
    Send-Vt $Pane ($esc + '[2J' + $esc + '[5;8H' + $Marker)
    $null = Control @('wait-for-text','--pane',"$Pane",'--timeout','15',$Marker)
    Get-CursorCell 'palette-ssh' $Marker
}
function Expect-Shape([int]$Id, [string]$Name) {
    try { $null = Wait-Until "native $Name pointer" { [PointerProbe]::IsShape($Id) } }
    catch { throw "$_ $([PointerProbe]::Describe($Id))" }
}
function Move-Pointer([int]$X, [int]$Y) {
    if ([FixtureMessages]::GetForegroundWindow() -ne $window) { throw 'Fixture lost foreground before pointer move' }
    if (![PointerProbe]::MoveInWindow($window, $X, $Y)) { throw "Could not inject mouse input at ($X,$Y) inside the fixture window" }
    $null = Wait-Until "pointer to reach ($X,$Y)" {
        $actual = [PointerProbe]::Position()
        [Math]::Abs($actual.X - $X) -le 1 -and [Math]::Abs($actual.Y - $Y) -le 1
    }
}

function Move-ToCell($Cell) {
    Move-Pointer ($Cell.X + $Cell.Width / 2) ($Cell.Y + $Cell.Height / 2)
}
function Get-PaneBounds([int]$Pane) {
    $byId = [System.Windows.Automation.PropertyCondition]::new(
        [System.Windows.Automation.AutomationElement]::AutomationIdProperty, "w11term-pane-$Pane")
    Wait-Until "canvas bounds for pane $Pane" {
        $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
        $doc = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $byId)
        if ($doc -and $doc.Current.BoundingRectangle.Height -gt 0) { $doc.Current.BoundingRectangle }
    }
}
function Test-LinkFooter($Bounds) {
    # The preview's blue accent is distinct from the gray status. Read only
    # the start of the 26-DIP strip, after verifying fixture ownership.
    $scale = [FixtureMessages]::GetDpiForWindow($window) / 96.0
    $pixels = [CursorCellProbe]::ReadPixels($window, $window,
        ($Bounds.Left + 12 * $scale), ($Bounds.Bottom - 22 * $scale), 56, (18 * $scale))
    foreach ($pixel in $pixels) {
        if (($pixel -band 255) - (($pixel -shr 16) -band 255) -gt 75) { return $true }
    }
    return $false
}
function Set-FollowMouse([bool]$Enabled) {
    Run-Palette 'Settings'
    $field = Wait-Until 'Settings search' { Find-Element 'Search settings' ([System.Windows.Automation.ControlType]::Edit) }
    $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern).SetValue('focus follows mouse')
    $condition = [System.Windows.Automation.AndCondition]::new(
        [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty, 'Focus follows mouse'),
        [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::IsTogglePatternAvailableProperty, $true)
    )
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $before = if ($Enabled) { 'Off' } else { 'On' }
    $toggle = Wait-Until "Focus follows mouse initially $before" {
        $item = $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants, $condition)
        if ($item -and $item.Current.IsEnabled -and !$item.Current.IsOffscreen) {
            $pattern = $item.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern)
            if ($pattern.Current.ToggleState -eq $before) { $pattern }
        }
    }
    $toggle.Toggle()
    $null = Wait-Until "Focus follows mouse saves $Enabled" {
        $settings = Read-AtomicFixtureJson $env:W11TERM_SETTINGS_PATH
        $settings.interaction.focusFollowsMouse -eq $Enabled
    }
    $null = Control @('focus-pane','--pane',"$right")
    Wait-Focus $right
}

$previous = [PointerProbe]::Position()
$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh','--cols','80','--rows','16') -WindowStyle Hidden -PassThru -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $window = Wait-InputWindow
    $null = Wait-Until 'control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $left = ((Control @('list')).sessions | Where-Object active).id
    $null = Control @('wait-for-text','--pane',"$left",'--timeout','15','ready')
    Show-CursorWindow
    Press-Key 0x77
    $right = Wait-Until 'focused right SSH split' { ((Control @('list')).sessions | Where-Object { $_.id -ne $left -and $_.active }).id }
    $null = Control @('wait-for-text','--pane',"$right",'--timeout','15','ready')
    $rightCell = Pane-Cell $right 'RightPointer'
    Press-Key 0x75
    Wait-Focus $left
    $leftCell = Pane-Cell $left 'LeftPointer'
    $leftBounds = Get-PaneBounds $left
    Press-Key 0x78
    Wait-Focus $right
    $menu = Wait-Until 'native tab menu' { Find-Element 'Tab menu' -Visible }
    $header = $menu.Current.BoundingRectangle
    Move-Pointer ($header.X + $header.Width / 2) ($header.Y + $header.Height / 2)
    Send-Vt $left ($esc + ']22;pointer' + $bell + 'left-shape-ready')
    $null = Control @('wait-for-text','--pane',"$left",'--timeout','15','left-shape-ready')
    Move-ToCell $leftCell
    Expect-Shape 32649 'hand after entering the left pane'
    $stationary = [PointerProbe]::Position()
    Send-Vt $left ($esc + ']22;crosshair' + $bell)
    Expect-Shape 32515 'crosshair in the unfocused left pane'
    Wait-Focus $right # Hover does not focus a split by default.
    Send-Vt $right ($esc + ']22;wait' + $bell + 'right-shape-ready')
    $null = Control @('wait-for-text','--pane',"$right",'--timeout','15','right-shape-ready')
    if (![PointerProbe]::IsShape(32515)) { throw 'A neighboring SSH pane changed the pointer' }

    Send-Vt $left ($esc + ']22;>help,ew-resize' + $bell)
    Expect-Shape 32644 'horizontal resize at the stationary pointer'
    Send-Vt $left ($esc + ']22;<' + $bell)
    Expect-Shape 32651 'help restored by pop'
    Send-Vt $left ($esc + '[?1049h' + $esc + ']22;text' + $bell)
    Expect-Shape 32513 'alternate-screen text'
    Send-Vt $left ($esc + '[?1049l')
    Expect-Shape 32651 'primary-screen help restored'
    Send-Vt $left ($esc + ']22;' + $bell)
    Expect-Shape 32512 'default after OSC 22 reset'
    $actual = [PointerProbe]::Position()
    if ($actual.X -ne $stationary.X -or $actual.Y -ne $stationary.Y) { throw 'Pointer moved during stationary checks' }

    Move-ToCell $rightCell
    Expect-Shape 32514 'right pane wait'
    Move-Pointer ($header.X + $header.Width / 2) ($header.Y + $header.Height / 2)
    Expect-Shape 32512 'default on the tab menu'
    Wait-Focus $right

    # OSC 8 hides the destination behind a caption. Hover in the unfocused
    # pane without clicking, opening the browser or disturbing keyboard input.
    Send-Vt $left ($esc + '[5;8H' + $esc + ']8;;https://example.test/docs' + $bell +
        'Dashboard' + $esc + ']8;;' + $bell)
    $null = Control @('wait-for-text','--pane',"$left",'--timeout','15','Dashboard')
    $null = Wait-Until 'plain status before hover' { !(Test-LinkFooter $leftBounds) }
    Move-ToCell $leftCell
    $null = Wait-Until 'web origin in left footer' { Test-LinkFooter $leftBounds }
    Wait-Focus $right
    Move-Pointer ($header.X + $header.Width / 2) ($header.Y + $header.Height / 2)
    $null = Wait-Until 'ordinary status on pointer leave' { !(Test-LinkFooter $leftBounds) }
    Send-Vt $left ($esc + '[5;8HLeftPointer')
    $null = Control @('wait-for-text','--pane',"$left",'--timeout','15','LeftPointer')

    Set-FollowMouse $true
    Send-Vt $left ($esc + ']22;crosshair' + $bell + $esc + '[7;1Hkeys-')
    $null = Control @('wait-for-text','--pane',"$left",'--timeout','15','keys-')
    Move-ToCell $rightCell
    Expect-Shape 32514 'right pane after enabling focus follows mouse'
    Move-ToCell $leftCell
    Expect-Shape 32515 'crosshair after moving left'
    Wait-Focus $left
    foreach ($c in 'moved'.ToCharArray()) { Post-Key 0x102 ([uint32]$c) }
    $null = Control @('wait-for-text','--pane',"$left",'--timeout','15','keys-moved')
    # Press and release must stay together even if the pointer crosses the divider.
    Post-Key 0x100 0x31
    try {
        $null = Control @('wait-for-text','--pane',"$left",'--timeout','15','keys-moved1')
        Move-ToCell $rightCell
        Expect-Shape 32514 'right pane while still typing in the left pane'
        Wait-Focus $left
    } finally {
        Post-Key 0x101 0x31
    }
    Post-Key 0x102 0x32
    $null = Control @('wait-for-text','--pane',"$left",'--timeout','15','keys-moved12')
    Move-ToCell $leftCell
    Expect-Shape 32515 'back over the left pane after releasing the key'
    Move-ToCell $rightCell
    Expect-Shape 32514 'wait after moving right'
    Wait-Focus $right

    # Explicit keyboard focus must survive removing and restoring the split under the pointer.
    $stationary = [PointerProbe]::Position()
    Press-Key 0x75
    Wait-Focus $left
    $null = Control @('zoom-pane','--pane',"$left",'--on')
    $null = Wait-Until 'only the left split visible' { @((Control @('list')).sessions | Where-Object visible).Count -eq 1 }
    $null = Control @('zoom-pane','--pane',"$left",'--off')
    $null = Wait-Until 'both splits restored' { @((Control @('list')).sessions | Where-Object visible).Count -eq 2 }
    $actual = [PointerProbe]::Position()
    if ($actual.X -ne $stationary.X -or $actual.Y -ne $stationary.Y) { throw 'Pointer moved during zoom' }
    Wait-Focus $left

    Move-ToCell $leftCell
    Expect-Shape 32515 'restored left pane'
    Run-Palette 'Find in scrollback    Ctrl+Shift+F'
    $null = Wait-PickerEditor 'Find in scrollback' 'opening Find'
    Move-ToCell $rightCell
    Expect-Shape 32514 'right pane while Find owns keyboard input'
    Wait-Focus $left
    $null = Wait-PickerEditor 'Find in scrollback' 'crossing the divider during Find'
    Press-Key 27
    $null = Wait-Until 'Find dismissed' { !(Find-Element 'Find in scrollback' ([System.Windows.Automation.ControlType]::Edit)) }
    Wait-Focus $left

    Set-FollowMouse $false
    Move-ToCell $leftCell
    Expect-Shape 32515 'left pane after disabling focus follows mouse'
    Wait-Focus $right
} finally {
    $null = [PointerProbe]::SetPhysicalCursorPos($previous.X, $previous.Y)
    Close-FixtureApp $app
}
