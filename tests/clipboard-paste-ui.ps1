[CmdletBinding()]
param([Parameter(Mandatory)][string]$Gui, [Parameter(Mandatory)][string]$Cli,
      [Parameter(Mandatory)][string]$State)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'support/native-ui.ps1')
$env:W11TERM_DATA_DIR = Join-Path $State 'data'
$env:W11TERM_SETTINGS_PATH = Join-Path $State 'appearance.json'
$realClipboard = $env:W11TERM_VERIFY_HOSTED_PASTE -ceq '1'
if ($realClipboard) {
    if ($env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted') {
        throw 'Real clipboard and desktop input are restricted to a disposable GitHub-hosted runner'
    }
    Remove-Item Env:W11TERM_TEST_PASTE_FILE -ErrorAction SilentlyContinue
    Add-Type -AssemblyName System.Windows.Forms
    . (Join-Path $PSScriptRoot 'support/clipboard.ps1')
    Add-Type @'
using System;
using System.Runtime.InteropServices;
public static class PastePointer {
    [StructLayout(LayoutKind.Sequential)] struct Point { public int X, Y; }
    [StructLayout(LayoutKind.Sequential)] struct Rect { public int L, T, R, B; }
    [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool GetClientRect(IntPtr hwnd, out Rect rect);
    [DllImport("user32.dll")] static extern bool ClientToScreen(IntPtr hwnd, ref Point point);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(Point point);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr hwnd, uint flag);
    [DllImport("user32.dll")] static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] static extern void mouse_event(uint flag, uint x, uint y, uint data, UIntPtr extra);
    public static void RightClick(IntPtr hwnd) {
        Rect rect;
        if (GetForegroundWindow() != hwnd || !GetClientRect(hwnd, out rect))
            throw new InvalidOperationException("Fixture window is not foreground");
        var point = new Point { X = rect.R / 2, Y = rect.B / 2 };
        if (!ClientToScreen(hwnd, ref point) || GetAncestor(WindowFromPoint(point), 2) != hwnd ||
            !SetCursorPos(point.X, point.Y) || GetForegroundWindow() != hwnd)
            throw new InvalidOperationException("Fixture terminal does not own the pointer target");
        mouse_event(8, 0, 0, 0, UIntPtr.Zero);
        mouse_event(16, 0, 0, 0, UIntPtr.Zero);
    }
}
'@
} else {
    $env:W11TERM_TEST_PASTE_FILE = Join-Path $State 'private-clipboard.txt'
}
$trace = [IO.File]::ReadAllText((Join-Path $State 'peer-trace-path.txt'))
$expected = [Collections.Generic.List[byte]]::new()
$utf8 = [Text.UTF8Encoding]::new($false,$true)
$esc = [string][char]27
$snow = [string][char]0x96ea
$button = [System.Windows.Automation.ControlType]::Button
$profiles = Join-Path $State 'profiles.json'
$account = (Get-Content -Raw -LiteralPath $profiles | ConvertFrom-Json).profiles.'palette-ssh'
$pasteNotices = @{
    'multiple lines' = 'The clipboard contains multiple lines.'
    '5,120' = 'The clipboard exceeds 5,120 UTF-16 code units.'
    'both' = 'The clipboard contains multiple lines and exceeds 5,120 UTF-16 code units.'
    'control characters' = 'The clipboard contains control or escape characters.'
    'one line' = 'Review the joined text. Line breaks and tabs become spaces. No Enter is added.'
}
$oneLine = 'Paste as one line' + [char]0x2026

function Set-FixtureClipboard([string]$Value) {
    if (!$realClipboard) { [IO.File]::WriteAllText($env:W11TERM_TEST_PASTE_FILE,$Value,$utf8); return }
    $before = [FixtureClipboard]::GetClipboardSequenceNumber()
    $null = Wait-Until 'set clipboard text on the hosted runner' {
        try {
            [Windows.Forms.Clipboard]::SetText($Value, [Windows.Forms.TextDataFormat]::UnicodeText)
            [FixtureClipboard]::ContainsNewText($before,$Value)
        } catch [Runtime.InteropServices.ExternalException] { $false }
    }
}
function Expect-Bytes([string]$Append) {
    $expected.AddRange($utf8.GetBytes($Append))
    $want = [Convert]::ToBase64String($expected.ToArray())
    try {
        $null = Wait-Until "exactly $($expected.Count) SSH input bytes" {
            [Convert]::ToBase64String((Read-PeerTrace $traceReader)) -ceq $want
        }
    } catch {
        $got = Read-PeerTrace $traceReader
        $i = 0
        while ($i -lt $expected.Count -and $i -lt $got.Length -and $expected[$i] -eq $got[$i]) { $i++ }
        throw "$_ Received $($got.Length) bytes; first difference at $i."
    }
}
function Fence([string]$Text) {
    $null = Control @('send-text','--pane',"$remote",'--no-paste','--base64',[Convert]::ToBase64String($utf8.GetBytes($Text)))
    Expect-Bytes $Text
}
function Terminal-Marker([string]$Text) {
    foreach ($char in $Text.ToCharArray()) { Post-Key 0x102 ([uint32]$char) }
    Expect-Bytes $Text
}
function Click([string]$Name) {
    Invoke-Button (Wait-Until "enabled '$Name'" { $b = Find-Element $Name $button; if ($b -and $b.Current.IsEnabled) { $b } })
}
function Start-Paste([string]$Route) {
    # A hosted runner can leave another window in front during a menu
    # transition. Request focus before dispatch, never retry a sent paste.
    if ($realClipboard -and [FixtureMessages]::GetForegroundWindow() -ne $window) {
        $null = [FixtureMessages]::SetForegroundWindow($window)
    }
    $null = Wait-Until "the fixture window to own foreground before $Route paste" {
        [FixtureMessages]::GetForegroundWindow() -eq $window
    }
    if ($realClipboard -and $Route -eq 'Right') { [PastePointer]::RightClick($window); return }
    if ($realClipboard -and $Route -in 'CtrlV','CtrlAltV','CtrlShiftV') {
        if ([FixtureMessages]::GetForegroundWindow() -ne $window) { throw 'Fixture does not own keyboard input' }
        $chord = if ($Route -eq 'CtrlAltV') { '^%v' } elseif ($Route -eq 'CtrlShiftV') { '^+v' } else { '^v' }
        [Windows.Forms.SendKeys]::SendWait($chord)
        return
    }
    $raw = $Route -in 'Raw','CtrlAltV'
    $name = if ($raw) { 'Paste raw (no bracketed paste)' } else { 'Paste' }
    Invoke-TabMenuAction $name -Submenu 'Clipboard'
}
function Wait-Prompt([string]$Primary, [string]$Reason) {
    $notice = $pasteNotices[$Reason]
    if (!$notice) { throw "Unknown confirmation reason '$Reason'" }
    $destination = "Paste into $($account.user)@$($account.host):$($account.port) (pane $remote)."
    try {
        $null = Wait-Until "'$Primary' confirmation for pane $remote with '$Reason' warning" {
            (Find-Element 'Confirm paste' -Visible) -and (Find-Element $Primary $button -Visible) -and
                (Find-Element $destination -Visible) -and (Find-Element $notice -Visible)
        }
    } catch {
        $dialog = [bool](Find-Element 'Confirm paste' -Visible)
        $action = [bool](Find-Element $Primary $button -Visible)
        $matchesPane = [bool](Find-Element $destination -Visible)
        $warnings = @($pasteNotices.Keys | Sort-Object | Where-Object {
            Find-Element $pasteNotices[$_] -Visible
        }) -join ', '
        $foreground = [FixtureMessages]::GetForegroundWindow()
        $root = [FixtureMessages]::WindowRoot($foreground)
        $focus = [FixtureMessages]::ForegroundFocus()
        throw "$_ Dialog=$dialog Action=$action Destination=$matchesPane Warnings=[$warnings] Foreground=$foreground Root=$root Focus=$focus Fixture=$window Expected bytes=$($expected.Count)"
    }
}
function Wait-LineEditor([string]$Expected) {
    return Wait-Until 'focused one-line paste text with the full draft' {
        try {
            $field = Find-Element 'One-line paste text' ([System.Windows.Automation.ControlType]::Edit) -Visible
            if (!$field -or !$field.Current.HasKeyboardFocus) { return }
            $value = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
            if ($value.Current.Value -ceq $Expected) { $value }
        } catch {
            if (!(Test-RetiredNativeProvider $_)) { throw }
        }
    }
}
function Wait-EditedLine([string]$Text) {
    $status = "$($utf8.GetByteCount($Text)) / 4,096 UTF-8 bytes"
    $null = Wait-Until 'validated draft with updated UTF-8 count' {
        $accept = Find-Element 'Paste edited line' $button
        $accept -and $accept.Current.IsEnabled -and (Find-Element $status -Visible)
    }
}

function Toggle-Join {
    $join = Wait-Until 'option to join the original clipboard lines' {
        Find-Element 'Join as one line' ([System.Windows.Automation.ControlType]::CheckBox) -Visible
    }
    $join.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
}

function Wait-ClipboardPreview([string]$Display, [int]$Lines, [int]$Bytes) {
    $type = [System.Windows.Automation.ControlType]::Text
    $lineWord = if ($Lines -eq 1) { 'line' } else { 'lines' }
    $byteWord = if ($Bytes -eq 1) { 'byte' } else { 'bytes' }
    $summary = "$Lines $lineWord $([char]0xb7) $Bytes UTF-8 $byteWord"
    $forms = @($Display, $Display.Replace("`n", "`r`n"), $Display.Replace("`n", "`r")) | Select-Object -Unique
    $null = Wait-Until "read-only Clipboard preview with $summary and the expected text" {
        if (!(Find-Element 'Clipboard preview' $type -Visible) -or !(Find-Element $summary $type -Visible)) { return }
        foreach ($form in $forms) {
            if (Find-Element $form $type -Visible) { return $true }
        }
    }
}
function Wait-NoPrompt {
    $null = Wait-Until 'paste confirmation dismissed' { !(Find-Element 'Confirm paste') }
}
function Wait-TerminalInput {
    Wait-NoPrompt
    # The dialog can disappear from UI Automation before WinUI delivers Closed
    # and restores the terminal key handler. Probe it with a local shortcut.
    $edit = [System.Windows.Automation.ControlType]::Edit
    $null = Wait-Until 'terminal shortcuts restored after paste confirmation' {
        if (Find-Element 'Search commands' $edit) { return $true }
        Press-Key 0x76
    }
    $null = Wait-PickerEditor 'Search commands' 'terminal input probe'
    Press-Key 27
    $null = Wait-Until 'terminal input probe closed' { !(Find-Element 'Search commands' $edit) }
}
function Finish-ObsoletePrompt($OldButton) {
    if (Find-Element 'Confirm paste') {
        try { if ($OldButton.Current.IsEnabled) { Invoke-Button $OldButton } }
        catch [System.Windows.Automation.ElementNotAvailableException] { } # removed concurrently
    }
    Wait-NoPrompt
}
function Get-MultilinePasteChoice {
    Find-Element 'Multiline paste warning' ([System.Windows.Automation.ControlType]::ComboBox)
}
function Get-SelectedMultilinePasteChoice {
    $field = Get-MultilinePasteChoice
    if ($field) {
        $selection = @($field.GetCurrentPattern([System.Windows.Automation.SelectionPattern]::Pattern).Current.GetSelection())
        if ($selection.Count -eq 1) { $selection[0].Current.Name }
    }
}
function Choose-Setting([string]$Name) {
    $field = Wait-Until 'multiline paste warning dropdown' { Get-MultilinePasteChoice }
    $field.SetFocus()
    $field.GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern).Expand()
    $choice = Wait-Until "visible multiline paste option '$Name'" {
        Find-Element $Name ([System.Windows.Automation.ControlType]::ListItem) -Visible
    }
    $choice.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    $null = Wait-Until "multiline paste option '$Name' selected" {
        (Get-SelectedMultilinePasteChoice) -ceq $Name
    }
    $dropdown = (Get-MultilinePasteChoice).GetCurrentPattern([System.Windows.Automation.ExpandCollapsePattern]::Pattern)
    if ($dropdown.Current.ExpandCollapseState -eq 'Expanded') { $dropdown.Collapse() }
}
function Read-InteractionSettings {
    $share = [IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete
    $stream = [IO.File]::Open($env:W11TERM_SETTINGS_PATH, [IO.FileMode]::Open, [IO.FileAccess]::Read, $share)
    $reader = [IO.StreamReader]::new($stream)
    try { ($reader.ReadToEnd() | ConvertFrom-Json).interaction } finally { $reader.Dispose() }
}
function Back-ToSsh {
    $tab = Wait-Until 'SSH terminal tab' { Find-Element 'palette-ssh' ([System.Windows.Automation.ControlType]::TabItem) }
    $tab.GetCurrentPattern([System.Windows.Automation.SelectionItemPattern]::Pattern).Select()
    Wait-Focus $remote
    Wait-TerminalInput
}

function Toggle-CtrlV([bool]$Enabled) {
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $byName = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty,'Send Ctrl+V to the terminal')
    $canToggle = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::IsTogglePatternAvailableProperty,$true)
    $condition = [System.Windows.Automation.AndCondition]::new($byName,$canToggle)
    $toggle = Wait-Until 'Ctrl+V switch' { $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition) }
    $toggle.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    $null = Wait-Until "saved Ctrl+V forwarding set to $Enabled" {
        (Read-InteractionSettings).sendCtrlVToTerminal -eq $Enabled
    }
}

function Set-OneLineShortcut([switch]$Clear) {
    Run-Palette 'Settings'
    Click 'Keyboard'
    Click "Edit $oneLine"
    $field = Wait-Until 'one-line paste shortcut editor' { Find-Element "Shortcut for $oneLine" }
    $value = $field.GetCurrentPattern([System.Windows.Automation.ValuePattern]::Pattern)
    if ($Clear) {
        if ($value.Current.Value -cne 'F6') { throw 'Saved paste shortcut missing' }
        Click 'Clear shortcut'
    } else {
        if ($value.Current.Value) { throw 'Paste as one line should start unassigned' }
        $value.SetValue('F6')
        Click 'Save shortcut'
    }
    $null = Wait-Until 'paste shortcut saved' { Find-Element "Edit $oneLine" $button }
    $saved = (Get-Content -Raw -LiteralPath $env:W11TERM_SETTINGS_PATH | ConvertFrom-Json).shortcuts.paste_one_line
    if (($Clear -and $saved) -or (!$Clear -and $saved -cne 'F6')) { throw "Unexpected saved binding '$saved'" }
    Click 'Back to settings'
    Back-ToSsh
}

$app = Start-Process -FilePath $Gui -ArgumentList @('--profiles',('"' + $profiles + '"'),'--profile','palette-ssh') -PassThru -WindowStyle Hidden -RedirectStandardError (Join-Path $State 'gui.log')
try {
    $traceReader = Open-PeerTraceReader $trace
    $window = Wait-InputWindow
    $null = Wait-Until 'fixture control pipe' { Test-Path -LiteralPath (Get-ControlManifestPath $app.Id) }
    $remote = (Control @('list')).sessions[0].id
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','ready')
    # Both real and file-backed clipboards use the foreground-only prompt.
    $null = Wait-Until 'terminal toolbar mounted' { Find-Element 'New tab' $button -Visible }
    if ([FixtureMessages]::GetForegroundWindow() -ne $window -and
        ![FixtureMessages]::SetForegroundWindow($window)) {
        # As in the OSC 52 fixture, let the test window restore itself
        # on its own UI thread if Windows declines startup activation.
        $null = [FixtureMessages]::ShowWindowAsync($window, 7)
        $null = Wait-Until 'paste fixture to minimize' { [FixtureMessages]::IsIconic($window) }
        $null = [FixtureMessages]::ShowWindowAsync($window, 9)
    }
    Set-FixtureClipboard 'first/'
    Start-Paste 'Right'
    Expect-Bytes 'first/'
    $prepared = "two`nlines $snow"
    $plain = $prepared + '  '
    $preparedBytes = $utf8.GetByteCount($prepared)
    Set-FixtureClipboard $plain
    Start-Paste 'CtrlV'
    Wait-Prompt 'Paste' 'multiple lines'
    Click 'Cancel'
    Wait-TerminalInput
    Terminal-Marker 'after-cancel/'
    Start-Paste 'CtrlV'
    Wait-Prompt 'Paste' 'multiple lines'
    Wait-ClipboardPreview $prepared 2 $preparedBytes
    Set-FixtureClipboard 'discard-replacement'
    Toggle-Join
    Wait-Prompt 'Paste one line' 'one line'
    Wait-ClipboardPreview "two lines $snow" 1 $preparedBytes
    Toggle-Join
    Wait-Prompt 'Paste' 'multiple lines'
    Wait-ClipboardPreview $prepared 2 $preparedBytes
    Click 'Paste'
    Wait-NoPrompt
    Expect-Bytes ($prepared.Replace("`n", "`r"))
    Wait-TerminalInput

    # The tab menu freezes the joined bytes, including a Windows path and
    # spaces inside quotes. Replacing the clipboard cannot change the offer.
    $wrappedPath = "  rg  'a  b'  `r`n`t`r`n    C:\src`t$snow`r"
    $joined = "  rg  'a  b' C:\src $snow"
    Set-FixtureClipboard $wrappedPath
    Invoke-TabMenuAction $oneLine -Submenu 'Clipboard'
    Wait-Prompt 'Paste one line' 'one line'
    Wait-ClipboardPreview $joined 1 ($utf8.GetByteCount($joined))
    Set-FixtureClipboard 'discard-replacement'
    Click 'Edit one-line paste'
    $value = Wait-LineEditor $joined
    $value.SetValue('discard-example')
    Wait-EditedLine 'discard-example'
    Click 'Restore joined text'
    Wait-ClipboardPreview $joined 1 ($utf8.GetByteCount($joined))
    Click 'Paste one line'
    Wait-NoPrompt
    Expect-Bytes $joined
    Wait-TerminalInput

    $controlText = 'discard-control/' + $esc + [char]9 + '\t'
    Set-FixtureClipboard $controlText
    Start-Paste 'Raw'
    Wait-Prompt 'Paste raw' 'control characters'
    Wait-ClipboardPreview 'discard-control/\u{1b}\t\\t' 1 ($utf8.GetByteCount($controlText))
    Click 'Cancel'
    Wait-TerminalInput

    $excerptText = @('discard-begin', 'two', 'three', 'omitted', 'five', 'six', 'end') -join "`n"
    $excerptBytes = $utf8.GetByteCount($excerptText)
    Set-FixtureClipboard $excerptText
    Start-Paste 'Raw'
    Wait-Prompt 'Paste raw' 'multiple lines'
    if (Find-Element 'Join as one line') { throw 'Raw paste cannot offer a text transformation' }
    if (Find-Element 'Edit one-line paste') { throw 'Raw paste cannot offer an editor' }
    Wait-ClipboardPreview "discard-begin`ntwo`nthree" 7 $excerptBytes
    Wait-ClipboardPreview "five`nsix`nend" 7 $excerptBytes
    $null = Wait-Until 'explicit omission label between the excerpts' {
        Find-Element 'Preview omits 9 UTF-8 bytes' ([System.Windows.Automation.ControlType]::Text) -Visible
    }
    Click 'Cancel'
    Wait-TerminalInput

    $mode = $esc + '[?2004hbrackets-on'
    Fence $mode
    $null = Control @('wait-for-text','--pane',"$remote",'--timeout','15','brackets-on')
    $crlf = [Environment]::NewLine
    $wrapped = "wrapped $snow$crlf"
    Set-FixtureClipboard $wrapped
    Start-Paste 'Normal'
    Expect-Bytes ($esc + '[200~' + $wrapped + $esc + '[201~')
    Wait-TerminalInput

    # The palette action always reviews, including with brackets active.
    Set-FixtureClipboard ("printf`n  $snow`n")
    Run-Palette $oneLine
    Wait-Prompt 'Paste one line' 'one line'
    Wait-ClipboardPreview "printf $snow" 1 ($utf8.GetByteCount("printf $snow"))
    Click 'Paste one line'
    Wait-NoPrompt
    Expect-Bytes ($esc + '[200~printf ' + $snow + $esc + '[201~')
    Wait-TerminalInput

    # Live remapping must preserve review, bracket encoding and the original
    # shell. Clearing the shortcut hands F6 straight back to SSH.
    Set-OneLineShortcut
    Set-FixtureClipboard ("assigned" + $crlf + "key")
    Press-Key 0x75
    Wait-Prompt 'Paste one line' 'one line'
    Wait-ClipboardPreview 'assigned key' 1 12
    Click 'Paste one line'
    Wait-NoPrompt
    Expect-Bytes ($esc + '[200~assigned key' + $esc + '[201~')
    Wait-TerminalInput
    Invoke-TabMenuAction "$oneLine    F6" -Submenu 'Clipboard'
    Wait-Prompt 'Paste one line' 'one line'
    Click 'Cancel'
    Wait-TerminalInput
    Set-OneLineShortcut -Clear
    Press-Key 0x75
    Expect-Bytes ($esc + '[17~')
    $raw = "raw $snow$crlf" + [char]9 + " $crlf"
    Set-FixtureClipboard $raw
    Start-Paste 'CtrlAltV'
    Wait-Prompt 'Paste raw' 'multiple lines'
    Click 'Paste raw'
    Wait-NoPrompt
    Expect-Bytes $raw

    # UTF-16 measurement has a different boundary from both UTF-8 bytes and scalars.
    $atLimit = [char]::ConvertFromUtf32(0x1f600) * 2560
    Set-FixtureClipboard $atLimit
    Start-Paste 'Raw'
    Expect-Bytes $atLimit
    # The SSH peer can receive the first payload while the Clipboard
    # submenu still has focus. Prove terminal input is back before opening
    # the same flyout again. Never retry either paste.
    Wait-TerminalInput
    Set-FixtureClipboard ($atLimit + '!')
    Start-Paste 'Raw'
    Wait-Prompt 'Paste raw' '5,120'
    Click 'Cancel'
    Wait-TerminalInput
    Terminal-Marker 'after-large/'

    Run-Palette 'Settings'
    $null = Wait-Until 'Automatic multiline paste option selected by default' {
        (Get-SelectedMultilinePasteChoice) -ceq 'Automatic'
    }
    Choose-Setting 'Always'
    $null = Wait-Until 'saved Always multiline preference' {
        (Read-InteractionSettings).multiLinePasteWarning -ceq 'always'
    }
    Toggle-CtrlV $true
    Back-ToSsh
    if ($realClipboard) {
        Set-FixtureClipboard 'shift-paste'
        Start-Paste 'CtrlV'
        Expect-Bytes ([string][char]0x16)
        Start-Paste 'CtrlShiftV'
        Expect-Bytes ($esc + '[200~shift-paste' + $esc + '[201~')
    }
    Set-FixtureClipboard $wrapped
    Start-Paste 'Normal'
    Wait-Prompt 'Paste' 'multiple lines'
    Click 'Cancel'
    Wait-TerminalInput

    # The toggle uses the original offer, even after the clipboard changes.
    Set-FixtureClipboard ("printf" + $crlf + "  '$snow'")
    Start-Paste 'Normal'
    Wait-Prompt 'Paste' 'multiple lines'
    Set-FixtureClipboard 'discard-replacement'
    Toggle-Join
    Wait-Prompt 'Paste one line' 'one line'
    $line = "printf '$snow'"
    Wait-ClipboardPreview $line 1 ($utf8.GetByteCount($line))
    Click 'Edit one-line paste'
    $value = Wait-LineEditor $line
    $value.SetValue("discard-first" + $crlf + 'second')
    $null = Wait-Until 'a line break disables paste and explains why' {
        $accept = Find-Element 'Paste edited line' $button
        $accept -and !$accept.Current.IsEnabled -and (Find-Element 'Remove line breaks, tabs, control characters, or hidden formatting.')
    }
    $edited = "  printf 'new $snow'  "
    $value.SetValue($edited)
    Wait-EditedLine $edited
    Toggle-Join
    Wait-Prompt 'Paste' 'multiple lines'
    Toggle-Join
    $null = Wait-LineEditor $edited
    Wait-EditedLine $edited
    Click 'Paste edited line'
    Wait-NoPrompt
    Expect-Bytes ($esc + '[200~' + $edited + $esc + '[201~')
    Wait-TerminalInput

    # A reconnect may close the dialog immediately or invalidate its ticket
    # on acceptance. Either path must leave the new transport untouched.
    Set-FixtureClipboard ("discard-stale" + $crlf + 'generation')
    Start-Paste 'Raw'
    Wait-Prompt 'Paste raw' 'multiple lines'
    $oldButton = Find-Element 'Paste raw' $button
    $before = (Control @('list')).sessions[0].connection_generation
    Fence ([string][char]4)
    $null = Wait-Until 'new SSH generation after fixture drops the link' {
        (Control @('list')).sessions[0].connection_generation -gt $before
    }
    Finish-ObsoletePrompt $oldButton
    Fence 'after-reconnect/'

    Set-FixtureClipboard ("discard-focus" + $crlf + 'wrong-pane')
    Start-Paste 'Raw'
    Wait-Prompt 'Paste raw' 'multiple lines'
    $oldButton = Find-Element 'Paste raw' $button
    $local = (Control @('open','--profile','Palette PowerShell','--activate')).pane
    Wait-Focus $local
    $null = Control @('wait-for-text','--pane',"$local",'--timeout','15','PS ')
    Finish-ObsoletePrompt $oldButton
    if ((Control @('get-text','--pane',"$local")).text.Contains('discard-focus')) { throw 'Pending SSH text reached PowerShell' }
    Back-ToSsh
    Run-Palette 'Settings'
    $null = Wait-Until 'saved Always multiline paste option restored in Settings' {
        (Get-SelectedMultilinePasteChoice) -ceq 'Always'
    }
    Toggle-CtrlV $false
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($window)
    $byName = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::NameProperty,'Warn about large pastes')
    $canToggle = [System.Windows.Automation.PropertyCondition]::new([System.Windows.Automation.AutomationElement]::IsTogglePatternAvailableProperty,$true)
    $condition = [System.Windows.Automation.AndCondition]::new($byName,$canToggle)
    $toggle = Wait-Until 'large paste warning switch' { $root.FindFirst([System.Windows.Automation.TreeScope]::Descendants,$condition) }
    $toggle.GetCurrentPattern([System.Windows.Automation.TogglePattern]::Pattern).Toggle()
    $null = Wait-Until 'saved large paste warning is off' {
        (Read-InteractionSettings).largePasteWarning -eq $false
    }
    Choose-Setting 'Never'
    $null = Wait-Until 'both warning preferences saved' {
        $settings = Read-InteractionSettings
        $settings.multiLinePasteWarning -ceq 'never' -and $settings.largePasteWarning -eq $false
    }
    Back-ToSsh
    Set-FixtureClipboard ("discard-one" + $crlf + 'line')
    Run-Palette $oneLine
    Wait-Prompt 'Paste one line' 'one line'
    Click 'Edit one-line paste'
    $value = Wait-LineEditor 'discard-one line'
    $value.SetValue('discard-edited')
    Wait-EditedLine 'discard-edited'
    Click 'Cancel'
    Wait-TerminalInput
    $unprompted = $atLimit + $crlf + 'disabled'
    Set-FixtureClipboard $unprompted
    Start-Paste 'Raw'
    Expect-Bytes $unprompted
    Fence 'ssh-still-live/'
} catch {
    $foreground = [FixtureMessages]::GetForegroundWindow()
    throw "$_ at $($_.ScriptStackTrace). Peer received $((Get-Item -LiteralPath $trace).Length) bytes. Foreground=$foreground Fixture=$window"
} finally {
    if ($traceReader) { $traceReader.Dispose() }
    Close-FixtureApp $app
}
